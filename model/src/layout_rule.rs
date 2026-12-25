//! Layout rules (ADR 0046, spec issue 416, PR L7): expectations about the model itself, such as
//! `model.curves = 0`, `Pallet.length = 1.8 m` or `model.floor_space_m2 <= 2000`, kept among the
//! model's expectations and agreed like them. They need no run and count in no scenario.
//!
//! A line names `model` and one of its layout figures, or an MU class and its length or width, a
//! comparison and a value, with no scope word, since nothing about them changes during a run. This
//! module reads and writes such lines, checks them against a model and judges them.

use crate::expect::{number, plain, skip_spaces, Comparison, LineError, Verdict};
use crate::figures::Bending;
use crate::overlap::Overlap;
use crate::types::read_number;
use crate::{Expectation, Layout, Model, Type};
use std::cell::LazyCell;

/// What a layout rule reads: a figure of the model's layout, or how large an MU class's MUs are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayoutFigure {
    FloorSpace,
    FloorLength,
    FloorWidth,
    CrossConveyors,
    /// The segments of conveyors' paths that bend.
    Curves,
    /// The pairs of objects taking the same floor, one passing under the other included.
    Overlaps,
    /// Those of them that would run into each other: one passing under the other isn't one.
    Collisions,
    /// The objects that don't fit in the hall.
    OutOfPlace,
    /// An MU class's length.
    Length,
    /// An MU class's width.
    Width,
}

/// What a layout figure is counted in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayoutUnit {
    /// Square metres, written plainly, as the figure's name says them.
    Area,
    /// Metres, written with a unit.
    Length,
    /// A whole number.
    Count,
}

impl LayoutFigure {
    pub const ALL: [LayoutFigure; 10] = [
        LayoutFigure::FloorSpace,
        LayoutFigure::FloorLength,
        LayoutFigure::FloorWidth,
        LayoutFigure::CrossConveyors,
        LayoutFigure::Curves,
        LayoutFigure::Overlaps,
        LayoutFigure::Collisions,
        LayoutFigure::OutOfPlace,
        LayoutFigure::Length,
        LayoutFigure::Width,
    ];

    /// As a line writes it, which for the model's is its name in [`crate::LayoutFigures`].
    pub fn name(self) -> &'static str {
        match self {
            LayoutFigure::FloorSpace => "floor_space_m2",
            LayoutFigure::FloorLength => "floor_length_m",
            LayoutFigure::FloorWidth => "floor_width_m",
            LayoutFigure::CrossConveyors => "cross_conveyors",
            LayoutFigure::Curves => "curves",
            LayoutFigure::Overlaps => "overlaps",
            LayoutFigure::Collisions => "collisions",
            LayoutFigure::OutOfPlace => "out_of_place",
            LayoutFigure::Length => "length",
            LayoutFigure::Width => "width",
        }
    }

    /// Whether it is an MU class's rather than the model's.
    pub fn of_mu_class(self) -> bool {
        matches!(self, LayoutFigure::Length | LayoutFigure::Width)
    }

    pub fn unit(self) -> LayoutUnit {
        match self {
            LayoutFigure::FloorSpace => LayoutUnit::Area,
            LayoutFigure::FloorLength | LayoutFigure::FloorWidth | LayoutFigure::Length | LayoutFigure::Width => LayoutUnit::Length,
            LayoutFigure::CrossConveyors | LayoutFigure::Curves | LayoutFigure::Overlaps | LayoutFigure::Collisions | LayoutFigure::OutOfPlace => LayoutUnit::Count,
        }
    }

    /// Whether an agent's change against an agreed rule on it is refused at once. The others are
    /// judged alone, since moving objects one by one can break them for a moment (ADR 0046).
    pub fn refused_at_once(self) -> bool {
        self.of_mu_class() || self == LayoutFigure::Curves
    }

    /// `value` in its unit, as a person reads it: `2904 m²`, `1.8 m` or `3`.
    pub fn written(self, value: f64) -> String {
        let to = |digits: f64| plain((value * digits).round() / digits);
        match self.unit() {
            LayoutUnit::Area => format!("{} m²", to(100.0)),
            LayoutUnit::Length => format!("{} m", to(1000.0)),
            LayoutUnit::Count => plain(value),
        }
    }
}

/// A layout rule, read from its line.
#[derive(Debug, Clone, PartialEq)]
pub struct LayoutRule {
    /// The MU class whose MUs it is about, those of the classes derived from it included, or
    /// `None` for the model.
    pub mu_class: Option<String>,
    pub figure: LayoutFigure,
    pub comparison: Comparison,
    /// In square metres, metres or a number.
    pub value: f64,
    /// How the line writes the value, such as `1800 mm`.
    written: String,
}

/// How far a value may lie from the rule's and still be the same, so that no sum of positions
/// breaks a rule through rounding.
const SAME: f64 = 1e-6;

/// How many objects or pairs a judgement's sentence names.
const NAMED: usize = 5;

/// The comparisons in the order a line is read for them.
const COMPARISONS: [Comparison; 6] = [Comparison::AtLeast, Comparison::AtMost, Comparison::NotEqual, Comparison::Above, Comparison::Below, Comparison::Equal];

pub(crate) const FORM: &str = "a layout rule is about the model itself: `model.<figure> <comparison> <value>`, its figures being floor_space_m2, floor_length_m, floor_width_m, cross_conveyors, curves, overlaps, collisions (overlaps but for one passing under another) and out_of_place, or `<MU class>.<length or width> <comparison> <value>`, such as `model.curves = 0`, `model.floor_space_m2 <= 2000` or `Pallet.length = 1.8 m`";

impl LayoutRule {
    /// Reads a line, `None` if it isn't about the layout but about a run, or nothing at all.
    /// Whether there is such an MU class is for [`Model::read_layout_rule`].
    pub fn parse(text: &str) -> Option<Result<LayoutRule, LineError>> {
        let chars: Vec<char> = text.chars().collect();
        let word_end = |from: usize| (from..chars.len()).find(|&i| chars[i].is_whitespace()).unwrap_or(chars.len());
        let word = |from: usize| chars[from..word_end(from)].iter().collect::<String>();
        let mut at = skip_spaces(&chars, 0);
        let aggregate = ["every", "mean"].contains(&word(at).as_str()).then_some(at);
        if aggregate.is_some() {
            at = skip_spaces(&chars, word_end(at));
        }
        // A name may hold dots, so it runs to the last one before a figure that a comparison, or
        // what is taken for one, follows.
        let found = (at..chars.len()).rev().filter(|&i| chars[i] == '.').find_map(|dot| {
            let end = (dot + 1..chars.len()).find(|&i| !(chars[i].is_ascii_alphanumeric() || chars[i] == '_')).unwrap_or(chars.len());
            let name: String = chars[dot + 1..end].iter().collect();
            let subject: String = chars[at..dot].iter().collect();
            let figure = LayoutFigure::ALL.into_iter().find(|figure| figure.name() == name && figure.of_mu_class() != (subject == "model"))?;
            let next = skip_spaces(&chars, end);
            let goes_on = next == chars.len() || "<>=!".contains(chars[next]) || (next > end && ["now", "always", "since", "last", "in", "not"].contains(&word(next).as_str()));
            (goes_on && !subject.ends_with(".entering_mu") && subject != "entering_mu").then_some((subject, figure, next))
        });
        let (subject, figure, at) = found?;
        Some(LayoutRule::after(&chars, aggregate, subject, figure, at).map_err(|(at, message)| LineError { at: at + 1, message }))
    }

    /// Reads what follows the figure, from `at`.
    fn after(chars: &[char], aggregate: Option<usize>, subject: String, figure: LayoutFigure, at: usize) -> Result<LayoutRule, (usize, String)> {
        if let Some(at) = aggregate {
            return Err((at, format!("a layout rule takes no `every` or `mean`: {FORM}")));
        }
        if subject.trim().is_empty() {
            return Err((0, format!("the line names no MU class before `.{}`: {FORM}", figure.name())));
        }
        if subject.trim() != subject {
            return Err((0, "a name can't start or end with spaces".into()));
        }
        if at == chars.len() {
            return Err((at, format!("the line ends before its comparison: {FORM}")));
        }
        let rest: String = chars[at..].iter().collect();
        let example = format!("`{subject}.{} {}`", figure.name(), if figure.unit() == LayoutUnit::Length { "= 1.8 m" } else { "<= 0" });
        let Some(comparison) = COMPARISONS.into_iter().find(|comparison| rest.starts_with(comparison.written())) else {
            let message = if rest.starts_with(['<', '>', '=', '!']) || rest.starts_with("in") || rest.starts_with("not") {
                format!("`{}` is compared with >=, <=, >, <, = or !=, such as {example}", figure.name())
            } else {
                format!("a layout rule has no scope word, since it is about the model and no run: write it such as {example}")
            };
            return Err((at, message));
        };
        let value_at = skip_spaces(chars, at + comparison.written().len());
        let typed = chars[value_at..].iter().collect::<String>().trim_end().to_string();
        if typed.is_empty() {
            return Err((value_at, "the line ends before its value".into()));
        }
        if typed.contains(['±']) || typed.contains("+-") || typed.contains("+/-") {
            return Err((value_at, "a layout rule takes no tolerance: write its lowest and highest value in two lines, with >= and <=".into()));
        }
        let (value, written) = figure.read(&typed).map_err(|message| (value_at, message))?;
        let mu_class = figure.of_mu_class().then_some(subject);
        Ok(LayoutRule { mu_class, figure, comparison, value, written })
    }

    /// The line in its canonical form.
    pub fn text(&self) -> String {
        format!("{}.{} {} {}", self.mu_class.as_deref().unwrap_or("model"), self.figure.name(), self.comparison.written(), self.written)
    }

    /// The value it compares with as the line writes it, such as `1.8 m`.
    pub fn value_text(&self) -> &str {
        &self.written
    }

    /// Whether `value`, in its figure's unit, meets it.
    pub fn holds(&self, value: f64) -> bool {
        self.comparison.holds(if (value - self.value).abs() <= SAME { self.value } else { value }, self.value)
    }

    /// How far `value` is on the wrong side of the rule's, 0 where it isn't.
    fn off_by(&self, value: f64) -> f64 {
        let over = if (value - self.value).abs() <= SAME { 0.0 } else { value - self.value };
        match self.comparison {
            Comparison::AtMost | Comparison::Below => over.max(0.0),
            Comparison::AtLeast | Comparison::Above => (-over).max(0.0),
            Comparison::Equal => over.abs(),
            Comparison::NotEqual | Comparison::In | Comparison::NotIn => 0.0,
        }
    }

    /// The same rule about the MU class `to` where it was about `from`, for a rename.
    pub fn renamed(&self, from: &str, to: &str) -> Option<LayoutRule> {
        (self.mu_class.as_deref() == Some(from)).then(|| LayoutRule { mu_class: Some(to.to_string()), ..self.clone() })
    }
}

impl LayoutFigure {
    /// A value as a line writes it, with its canonical form.
    fn read(self, typed: &str) -> Result<(f64, String), String> {
        match self.unit() {
            LayoutUnit::Count => match number(typed).filter(|value| value.fract() == 0.0) {
                Some(value) => Ok((value, plain(value))),
                None => Err(format!("`{}` is a whole number, such as `0`, not `{typed}`", self.name())),
            },
            LayoutUnit::Area => match number(typed.trim_end_matches("m²").trim_end_matches("m2").trim_end()) {
                Some(value) => Ok((value, plain(value))),
                None => Err(format!("`{}` is in square metres, written plainly, such as `2000`, not `{typed}`", self.name())),
            },
            LayoutUnit::Length => {
                let digits = typed.find(|c: char| !(c.is_ascii_digit() || c == '.')).unwrap_or(typed.len());
                let (amount, unit) = (number(&typed[..digits]), typed[digits..].trim());
                match amount.zip(read_number(&Type::Length, &typed.into())) {
                    Some((amount, metres)) => Ok((metres, format!("{} {}", plain(amount), if unit.is_empty() { "m" } else { unit }))),
                    None => Err(format!("`{}` is a length in {}, such as `1.8 m`, not `{typed}`", self.name(), crate::types::unit_names(&Type::Length))),
                }
            }
        }
    }
}

impl Expectation {
    /// Whether its line is a layout rule, sound or not: it then counts in no scenario.
    pub fn is_layout_rule(&self) -> bool {
        LayoutRule::parse(&self.text).is_some()
    }
}

/// What crabsim finds of one layout rule in the model as it is.
#[derive(Debug, Clone, PartialEq)]
pub struct LayoutJudgement {
    /// The line's place in `Model::lines`, as a `Bound`'s index.
    pub index: usize,
    pub rule: LayoutRule,
    /// Met or not met, or an error where it can't be told, such as what is out of place with no
    /// hall known. Never undecided.
    pub verdict: Verdict,
    /// What was found, in words: `3`, `2904 m²`, or an MU class's sizes, `1.8 m, 0.6 m`. `None`
    /// for an error.
    pub found: Option<String>,
    /// For a rule not met, what breaks it, naming the first objects; for an error, why.
    pub why: Option<String>,
    /// For a rule not met, the objects that have to do with it, by their places in the model's
    /// instances, in file order: every one a view can mark. None for the floor taken.
    pub objects: Vec<usize>,
    /// How far on the wrong side the model is, in the figure's unit, 0 once met: a change that
    /// makes it larger makes the model worse by this rule. Of an MU class, the sum over its sizes.
    pub off_by: f64,
}

/// One size an MU class's MUs have, and where it is said.
struct Size {
    metres: f64,
    /// The MU class whose MUs have it.
    class: String,
    /// The Source that gives it to its MUs in `mu_values`, by its place.
    source: Option<usize>,
}

impl Model {
    /// Reads a layout rule and checks that it fits this model, as [`Model::read_line`] does a line
    /// about a run: `None` if it isn't a layout rule.
    pub fn read_layout_rule(&self, text: &str) -> Option<Result<LayoutRule, String>> {
        let read = LayoutRule::parse(text)?.map_err(|error| error.to_string());
        Some(read.and_then(|rule| self.fits_layout_rule(&rule).map(|()| rule)))
    }

    fn fits_layout_rule(&self, rule: &LayoutRule) -> Result<(), String> {
        let Some(name) = rule.mu_class.as_deref().filter(|name| !self.is_mu_class(name)) else { return Ok(()) };
        let of_objects = self.instances.iter().any(|instance| instance.name == name) || self.class(name).is_some() || crate::BUILT_IN_OBJECT_CLASSES.contains(&name);
        Err(if of_objects {
            format!("`{name}` isn't an MU class: a layout rule on `{}` says how large MUs are, such as `Pallet.length = 1.8 m`", rule.figure.name())
        } else {
            format!("there is no MU class `{name}`{}", crate::suggest::did_you_mean(name, self.mu_classes()))
        })
    }

    /// Judges every layout rule of the model, the agreed ones and those waiting requests propose,
    /// `layout` being the one the model stands in, from [`Model::layout_in`]. For a model without
    /// problems. Works out only what its rules are about.
    pub fn judge_layout_rules(&self, layout: Option<&Layout>) -> Vec<LayoutJudgement> {
        let rules = self.lines().into_iter().enumerate().filter_map(|(index, line)| Some((index, LayoutRule::parse(&line.expectation.text)?.ok()?)));
        let measured = Measured {
            floor: LazyCell::new(|| self.floor()),
            bending: LazyCell::new(|| self.bending()),
            overlaps: LazyCell::new(|| self.overlaps()),
        };
        rules.map(|(index, rule)| self.judge_layout_rule(index, rule, layout, &measured)).collect()
    }

    fn judge_layout_rule<F, B, O>(&self, index: usize, rule: LayoutRule, layout: Option<&Layout>, measured: &Measured<F, B, O>) -> LayoutJudgement
    where
        F: FnOnce() -> (f64, f64),
        B: FnOnce() -> Bending,
        O: FnOnce() -> Vec<Overlap>,
    {
        let figure = rule.figure;
        let name = |&at: &usize| format!("`{}`", self.instances[at].name);
        let said = |before: &str, objects: &[usize], after: &str| if objects.is_empty() { String::new() } else { format!("{before}{}{after}", listed(objects.iter().map(name))) };
        // Its values, one but for an MU class, what a reader is told where they break it, and the
        // objects that do.
        let (values, why, objects): (Vec<f64>, String, Vec<usize>) = match figure {
            LayoutFigure::FloorSpace | LayoutFigure::FloorLength | LayoutFigure::FloorWidth => {
                let (length, width) = *measured.floor;
                let value = match figure {
                    LayoutFigure::FloorSpace => length * width,
                    LayoutFigure::FloorLength => length,
                    _ => width,
                };
                let side = |metres| LayoutFigure::FloorLength.written(metres);
                (vec![value], format!("the rectangle around all objects is {} long and {} wide", side(length), side(width)), Vec::new())
            }
            LayoutFigure::CrossConveyors => {
                let objects = measured.bending.cross_conveyors.clone();
                (vec![objects.len() as f64], said("the cross conveyors are ", &objects, ""), objects)
            }
            LayoutFigure::Curves => {
                let curves = &measured.bending.curves;
                let said = curves.iter().map(|(at, count)| format!("{} bends {}", name(at), if *count == 1 { "once".into() } else { format!("{count} times") }));
                (vec![curves.iter().map(|(_, count)| *count).sum::<usize>() as f64], listed(said), curves.iter().map(|(at, _)| *at).collect())
            }
            LayoutFigure::Overlaps | LayoutFigure::Collisions => {
                let counted: Vec<&Overlap> = measured.overlaps.iter().filter(|overlap| figure == LayoutFigure::Overlaps || !overlap.passes()).collect();
                let mut why = listed(counted.iter().map(|overlap| format!("{} and {} around {}", name(&overlap.pair.0), name(&overlap.pair.1), overlap.place())));
                let passing = counted.iter().filter(|overlap| overlap.passes()).count();
                if passing > 0 {
                    why += &format!(". {passing} of them {} one object passing under another, which `model.collisions` leaves out", if passing == 1 { "is" } else { "are" });
                }
                let mut objects: Vec<usize> = counted.iter().flat_map(|overlap| [overlap.pair.0, overlap.pair.1]).collect();
                objects.sort_unstable();
                objects.dedup();
                (vec![counted.len() as f64], why, objects)
            }
            LayoutFigure::OutOfPlace => match self.out_of_place(layout) {
                Some(objects) => (vec![objects.len() as f64], said("", &objects, if objects.len() == 1 { " doesn't fit in the hall, as the model's warnings say" } else { " don't fit in the hall, as the model's warnings say" }), objects),
                None => {
                    let why = match (&self.layout, layout) {
                        (None, _) => "the model stands in no layout, so nothing says what is out of place: have it stand in one that has a hall".to_string(),
                        (Some(stands), None) => format!("the layout `{}` can't be used, as the model's warnings say, so nothing says what is out of place", stands.name),
                        (Some(stands), Some(_)) => format!("nothing is known of the hall of `{}`, so nothing says what is out of place: give it an outline, pillars or areas to keep clear", stands.name),
                    };
                    return LayoutJudgement { index, rule, verdict: Verdict::Error, found: None, why: Some(why), objects: Vec::new(), off_by: 0.0 };
                }
            },
            LayoutFigure::Length | LayoutFigure::Width => {
                let class = rule.mu_class.as_deref().unwrap_or_default();
                let sizes = self.mu_sizes(class, figure == LayoutFigure::Length);
                let broken: Vec<&Size> = sizes.iter().filter(|size| !rule.holds(size.metres)).collect();
                let said = broken.iter().map(|size| {
                    let metres = figure.written(size.metres);
                    match size.source {
                        Some(source) => format!("the Source {} gives its `{}` {metres}", name(&source), size.class),
                        None if size.class == class => format!("`{class}` has {metres}"),
                        None => format!("`{}`, derived from it, has {metres}", size.class),
                    }
                });
                (sizes.iter().map(|size| size.metres).collect(), listed(said), broken.iter().filter_map(|size| size.source).collect())
            }
        };
        let met = values.iter().all(|&value| rule.holds(value));
        let mut found: Vec<String> = Vec::new();
        for written in values.iter().map(|&value| figure.written(value)) {
            if !found.contains(&written) {
                found.push(written);
            }
        }
        LayoutJudgement {
            index,
            verdict: if met { Verdict::Met } else { Verdict::NotMet },
            found: Some(found.join(", ")),
            why: Some(why).filter(|why| !met && !why.is_empty()),
            objects: if met { Vec::new() } else { objects },
            off_by: values.iter().map(|&value| rule.off_by(value)).sum(),
            rule,
        }
    }

    /// The sizes the MUs of `class` and of the classes derived from it have: each class's own, then
    /// those Sources give their MUs in place of it.
    fn mu_sizes(&self, class: &str, length: bool) -> Vec<Size> {
        let covered: Vec<&str> = self.mu_classes().into_iter().filter(|&name| name == class || self.chain(name).is_some_and(|(chain, built_in)| built_in == class || chain.iter().any(|link| link.name == class))).collect();
        let of = |kind: crabsim::MuKind| if length { kind.length } else { kind.width };
        let mut sizes: Vec<Size> =
            covered.iter().filter_map(|&name| Some(Size { metres: of(crate::mu_kind(&self.resolve_class(name)?.attributes)), class: name.to_string(), source: None })).collect();
        let sources = (0..self.instances.len()).filter(|&index| self.chain(&self.instances[index].class).is_some_and(|(_, built_in)| built_in == "Source"));
        for index in sources {
            let Some(attributes) = self.resolve(index).map(|resolved| resolved.attributes) else { continue };
            let given = attributes.mu_values.and_then(|values| if length { values.length } else { values.width });
            if let (Some(metres), Some(class)) = (given, attributes.mu_class.filter(|class| covered.contains(&class.as_str()))) {
                sizes.push(Size { metres, class, source: Some(index) });
            }
        }
        sizes
    }
}

/// What several rules may be about, each worked out once and only if one is.
struct Measured<F, B, O> {
    floor: LazyCell<(f64, f64), F>,
    bending: LazyCell<Bending, B>,
    overlaps: LazyCell<Vec<Overlap>, O>,
}

/// The first few, and how many more.
fn listed(items: impl ExactSizeIterator<Item = String>) -> String {
    let more = items.len().saturating_sub(NAMED);
    let mut said = items.take(NAMED).collect::<Vec<_>>().join(", ");
    if more > 0 {
        said += &format!(" and {more} more");
    }
    said
}
