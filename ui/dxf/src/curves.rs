//! Curves as points close enough together: arcs, ellipses, splines, and the arcs in a polyline.

use crate::shapes::Point;
use std::f64::consts::{PI, TAU};

/// The most points round a full circle, and the fewest.
const MOST: f64 = 256.0;
const FEWEST: f64 = 12.0;

/// How far points along a curve may leave the curve between them, in the drawing's unit.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Tolerance(pub(crate) f64);

impl Tolerance {
    /// How many pieces to draw a part of a circle of `radius` in.
    fn pieces(self, radius: f64, sweep: f64) -> usize {
        let step = (1.0 - (self.0 / radius.max(self.0)).min(1.0)).acos() * 2.0;
        let round = (TAU / step.max(1e-6)).clamp(FEWEST, MOST);
        ((round * sweep.abs() / TAU).ceil() as usize).max(1)
    }
}

/// An arc's points from the angle `from` over `sweep`, both in radians, counter-clockwise.
pub(crate) fn arc(centre: Point, radius: f64, from: f64, sweep: f64, tolerance: Tolerance) -> impl Iterator<Item = Point> {
    ellipse(centre, [radius, 0.0], [0.0, radius], from, sweep, tolerance)
}

/// A circle's points, the first again at the end. A quarter of them lies in each quarter, so what
/// is round is as wide in them as it is.
pub(crate) fn circle(centre: Point, radius: f64, tolerance: Tolerance) -> impl Iterator<Item = Point> {
    let pieces = tolerance.pieces(radius, TAU).next_multiple_of(4);
    (0..=pieces).map(move |piece| {
        let (sin, cos) = (TAU * piece as f64 / pieces as f64).sin_cos();
        [centre[0] + radius * cos, centre[1] + radius * sin]
    })
}

/// How far an arc given by two angles in degrees goes, counter-clockwise.
pub(crate) fn sweep(from_degrees: f64, to_degrees: f64) -> f64 {
    let sweep = (to_degrees - from_degrees).rem_euclid(360.0);
    // One that ends where it begins goes all the way round.
    (if sweep < 1e-9 { 360.0 } else { sweep }).to_radians()
}

/// Part of an ellipse, by its two half axes as vectors.
pub(crate) fn ellipse(centre: Point, major: Point, minor: Point, from: f64, sweep: f64, tolerance: Tolerance) -> impl Iterator<Item = Point> {
    let pieces = tolerance.pieces(major[0].hypot(major[1]).max(minor[0].hypot(minor[1])), sweep);
    (0..=pieces).map(move |piece| {
        let (sin, cos) = (from + sweep * piece as f64 / pieces as f64).sin_cos();
        [centre[0] + major[0] * cos + minor[0] * sin, centre[1] + major[1] * cos + minor[1] * sin]
    })
}

/// Adds the way from the last of `points` to `to`, an arc when `bulge` isn't 0: the tangent of a
/// quarter of its angle, counter-clockwise when above 0.
pub(crate) fn bulge_to(points: &mut Vec<Point>, to: Point, bulge: f64, tolerance: Tolerance) {
    let Some(&start) = points.last() else {
        points.push(to);
        return;
    };
    let (dx, dy) = (to[0] - start[0], to[1] - start[1]);
    let chord = dx.hypot(dy);
    if bulge.abs() < 1e-6 || chord == 0.0 {
        points.push(to);
        return;
    }
    let sweep = 4.0 * bulge.atan();
    let radius = chord / 2.0 / (sweep / 2.0).sin().abs();
    // The centre lies on the chord's middle line, to its left for less than half a circle.
    let away = (1.0 - bulge * bulge) / (4.0 * bulge);
    let centre = [start[0] + dx / 2.0 - dy * away, start[1] + dy / 2.0 + dx * away];
    let from = (start[1] - centre[1]).atan2(start[0] - centre[0]);
    let pieces = tolerance.pieces(radius, sweep);
    points.extend((1..pieces).map(|piece| {
        let (sin, cos) = (from + sweep * piece as f64 / pieces as f64).sin_cos();
        [centre[0] + radius * cos, centre[1] + radius * sin]
    }));
    points.push(to);
}

/// A spline by its control points: a B-spline of `degree` on `knots`, with a weight for each
/// control point or none.
pub(crate) struct Spline {
    pub(crate) degree: usize,
    pub(crate) knots: Vec<f64>,
    pub(crate) control: Vec<Point>,
    pub(crate) weights: Vec<f64>,
}

impl Spline {
    /// Its points, or `None` when its numbers don't fit together.
    pub(crate) fn points(&self, tolerance: Tolerance) -> Option<Vec<Point>> {
        let (degree, count) = (self.degree, self.control.len());
        let sorted = self.knots.windows(2).all(|pair| pair[0] <= pair[1]);
        if !(1..=16).contains(&degree) || count <= degree || self.knots.len() != count + degree + 1 || !sorted {
            return None;
        }
        let mut points = Vec::with_capacity((count - degree) * 8 + 1);
        for span in degree..count {
            let (from, to) = (self.knots[span], self.knots[span + 1]);
            if to <= from {
                continue;
            }
            if points.is_empty() {
                points.push(self.at(span, from));
            }
            // How far a curve leaves its chord grows with its bend, which the way round its
            // control points and its degree bound well enough. Halving a piece quarters it.
            let round: f64 = self.control[span - degree..=span].windows(2).map(|pair| (pair[1][0] - pair[0][0]).hypot(pair[1][1] - pair[0][1])).sum();
            let bend = round * (degree * (degree - 1)) as f64 / 16.0;
            let pieces = if degree == 1 { 1 } else { (bend / tolerance.0).sqrt().ceil().clamp(4.0, 64.0) as usize };
            points.extend((1..=pieces).map(|piece| self.at(span, from + (to - from) * piece as f64 / pieces as f64)));
        }
        Some(points)
    }

    /// The point at `t` in the span of knots `span`, by de Boor's algorithm.
    fn at(&self, span: usize, t: f64) -> Point {
        let degree = self.degree;
        let mut points: Vec<[f64; 3]> = (0..=degree)
            .map(|place| {
                let index = span - degree + place;
                let weight = self.weights.get(index).copied().filter(|&weight| weight > 0.0).unwrap_or(1.0);
                [self.control[index][0] * weight, self.control[index][1] * weight, weight]
            })
            .collect();
        for round in 1..=degree {
            for place in (round..=degree).rev() {
                let (low, high) = (self.knots[span - degree + place], self.knots[span + 1 + place - round]);
                let share = if high > low { (t - low) / (high - low) } else { 0.0 };
                points[place] = std::array::from_fn(|axis| points[place - 1][axis] * (1.0 - share) + points[place][axis] * share);
            }
        }
        let [x, y, weight] = points[degree];
        [x / weight, y / weight]
    }
}

/// A smooth curve through `through`, for a spline that gives only the points it goes through.
pub(crate) fn through(through: &[Point], closed: bool) -> Vec<Point> {
    let count = through.len();
    if count < 3 {
        return through.to_vec();
    }
    let at = |index: isize| match closed {
        true => through[index.rem_euclid(count as isize) as usize],
        false => through[index.clamp(0, count as isize - 1) as usize],
    };
    let spans = if closed { count } else { count - 1 };
    let mut points = vec![through[0]];
    for span in 0..spans as isize {
        let [p0, p1, p2, p3] = [at(span - 1), at(span), at(span + 1), at(span + 2)];
        points.extend((1..=8).map(|piece| {
            let t = f64::from(piece) / 8.0;
            std::array::from_fn(|axis| {
                let [a, b, c, d] = [p0[axis], p1[axis], p2[axis], p3[axis]];
                0.5 * (2.0 * b + (c - a) * t + (2.0 * a - 5.0 * b + 4.0 * c - d) * t * t + (3.0 * b - a - 3.0 * c + d) * t * t * t)
            })
        }));
    }
    points
}

/// The band a polyline with a width covers, piece by piece: `points` with the half width at each
/// one's start and end. Pieces of one width meet in a corner rather than leave a gap.
pub(crate) fn band(points: &[Point], halves: &[[f64; 2]], closed: bool) -> (Vec<Point>, Vec<u32>) {
    let (mut corners, mut indices) = (Vec::with_capacity(points.len() * 4), Vec::with_capacity(points.len() * 6));
    let direction = |piece: usize| {
        let ([ax, ay], [bx, by]) = (points[piece], points[piece + 1]);
        let length = (bx - ax).hypot(by - ay);
        if length > 0.0 { [(bx - ax) / length, (by - ay) / length] } else { [0.0, 0.0] }
    };
    let pieces = points.len().saturating_sub(1);
    // The way from the middle to the left corner where the pieces `before` and `after` meet.
    let corner = |before: usize, after: usize| {
        let ([ax, ay], [bx, by]) = (direction(before), direction(after));
        let (x, y) = (-(ay + by), ax + bx);
        // Cut off where the corner would run far out.
        let reach = (x * -by + y * bx).max(0.4 * x.hypot(y)).max(1e-9);
        [x / reach, y / reach]
    };
    for piece in 0..pieces {
        let [dx, dy] = direction(piece);
        if (dx, dy) == (0.0, 0.0) {
            continue;
        }
        let own = [-dy, dx];
        let begins = if piece > 0 { corner(piece - 1, piece) } else if closed { corner(pieces - 1, 0) } else { own };
        let ends = if piece + 1 < pieces { corner(piece, piece + 1) } else if closed { corner(piece, 0) } else { own };
        let first = corners.len() as u32;
        for (point, [x, y], half) in [(points[piece], begins, halves[piece][0]), (points[piece + 1], ends, halves[piece][1])] {
            corners.push([point[0] + x * half, point[1] + y * half]);
            corners.push([point[0] - x * half, point[1] - y * half]);
        }
        indices.extend([0, 1, 3, 0, 3, 2].map(|corner| first + corner));
    }
    (corners, indices)
}

/// A turn in radians as the angle it comes to from 0 to a full turn.
pub(crate) fn full_turn(from: f64, to: f64) -> f64 {
    let turn = (to - from).rem_euclid(TAU);
    if turn < 1e-9 { 2.0 * PI } else { turn }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bulge_of_one_is_half_a_circle_on_the_right_of_the_way() {
        let mut points = vec![[0.0, 0.0]];
        bulge_to(&mut points, [2.0, 0.0], 1.0, Tolerance(0.001));
        assert!(points.iter().all(|[x, y]| ((x - 1.0).hypot(*y) - 1.0).abs() < 1e-9), "{points:?}");
        assert!(points.iter().any(|[_, y]| *y < -0.99), "counter-clockwise from left to right goes below: {points:?}");
        assert_eq!(points.last(), Some(&[2.0, 0.0]));
        let mut other = vec![[0.0, 0.0]];
        bulge_to(&mut other, [2.0, 0.0], -0.5, Tolerance(0.001));
        assert!(other.iter().all(|[_, y]| *y >= 0.0), "{other:?}");
    }

    #[test]
    fn a_spline_goes_from_its_first_control_point_to_its_last() {
        let spline = Spline { degree: 3, knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0], control: vec![[0.0, 0.0], [0.0, 1.0], [1.0, 1.0], [1.0, 0.0]], weights: Vec::new() };
        let points = spline.points(Tolerance(0.001)).unwrap();
        assert_eq!((points[0], *points.last().unwrap()), ([0.0, 0.0], [1.0, 0.0]));
        assert_eq!(spline.at(3, 0.5), [0.5, 0.75]);
        let highest = points.iter().map(|[_, y]| *y).fold(0.0, f64::max);
        assert!((0.749..0.7501).contains(&highest), "within the tolerance of its middle: {highest}");
    }

    #[test]
    fn a_weighted_spline_is_a_circles_quarter() {
        let spline = Spline { degree: 2, knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0], control: vec![[1.0, 0.0], [1.0, 1.0], [0.0, 1.0]], weights: vec![1.0, std::f64::consts::FRAC_1_SQRT_2, 1.0] };
        assert!(spline.points(Tolerance(0.001)).unwrap().iter().all(|[x, y]| (x.hypot(*y) - 1.0).abs() < 1e-9));
    }

    #[test]
    fn splines_whose_numbers_dont_fit_are_refused() {
        let spline = |degree, knots: Vec<f64>| Spline { degree, knots, control: vec![[0.0, 0.0]; 3], weights: Vec::new() }.points(Tolerance(0.001));
        assert!(spline(3, vec![0.0; 7]).is_none() && spline(2, vec![0.0; 3]).is_none() && spline(0, vec![0.0; 4]).is_none());
        assert!(spline(2, vec![0.0, 0.0, 0.0, -1.0, 1.0, 1.0]).is_none());
    }

    #[test]
    fn a_bands_corner_has_no_gap() {
        let (corners, indices) = band(&[[0.0, 0.0], [2.0, 0.0], [2.0, 2.0]], &[[0.5, 0.5]; 2], false);
        assert_eq!((corners.len(), indices.len()), (8, 12));
        assert_eq!(corners[2..6], [[1.5, 0.5], [2.5, -0.5], [1.5, 0.5], [2.5, -0.5]]);
    }
}
