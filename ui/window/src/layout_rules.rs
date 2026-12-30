//! Layout rules in What the model must do (ADR 0046, spec issue 416, L9): expectations about the
//! model itself, such as `model.curves = 0`, which need no run and count in no scenario. Here are
//! the fields one is chosen in, what its row says, and the open model's rules as judged. They are
//! judged by the window itself, away from its drawing thread, after each change of the model or of
//! the hall it stands in: `get_status` judges them too, but on a very large model only seconds
//! after a change, and without the objects a canvas can mark. Plain Rust with no egui types.

use crate::expecting::{in_words, Unready, COMPARISONS, MODEL};
use crate::pick::Entry;
use crate::status::{capitalised, ExpectationLine, Tone};
use crabsim_model::expect::{Comparison, Verdict};
use crabsim_model::{Expectation, Hall, Layout, LayoutFigure, LayoutRule, LayoutUnit, LinePlace, Model, RequestState, TreeFolder};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// What a layout figure is in a few words, for a list, where each has one line.
pub fn says(figure: LayoutFigure) -> &'static str {
    match figure {
        LayoutFigure::FloorSpace => "the rectangle around all objects, in m²",
        LayoutFigure::FloorLength => "how long that rectangle is, along x",
        LayoutFigure::FloorWidth => "how wide that rectangle is, along y",
        LayoutFigure::CrossConveyors => "how many there are",
        LayoutFigure::Curves => "bends in the paths of conveyors",
        LayoutFigure::Overlaps => "pairs on the same floor, one above another too",
        LayoutFigure::Collisions => "pairs in each other's way, passing under is fine",
        LayoutFigure::OutOfPlace => "objects that don't fit in the hall of the model's layout",
        LayoutFigure::Length => "how long each MU of the class is",
        LayoutFigure::Width => "how wide each MU of the class is",
    }
}

/// Whether a line is a layout rule rather than about a run, one that isn't right yet included.
pub fn is_rule(text: &str) -> bool {
    LayoutRule::parse(text).is_some()
}

/// Whether `text` is a layout rule crabsim can judge in `model`, or why not.
pub fn check_rule(text: &str, model: &Model) -> Result<(), String> {
    match model.read_layout_rule(text) {
        Some(read) => read.map(drop).map_err(|why| capitalised(&why)),
        None => Err("This isn't a layout rule, such as `model.curves = 0`. What a run must show is an expectation of a scenario: add it there".to_string()),
    }
}

// ---------- The fields ----------

/// A layout rule's fields, as typed and chosen so far.
#[derive(Debug, Clone, PartialEq)]
pub struct RuleFields {
    /// `model`, or an MU class.
    pub subject: String,
    pub figure: Option<LayoutFigure>,
    pub comparison: Comparison,
    /// As typed: a bare number means the unit beside the field.
    pub value: String,
}

impl Default for RuleFields {
    /// About the model, as most rules are.
    fn default() -> RuleFields {
        RuleFields { subject: MODEL.to_string(), figure: None, comparison: Comparison::AtMost, value: String::new() }
    }
}

impl RuleFields {
    /// The fields that write `text`, none for a line that can't be read as a layout rule.
    pub fn of(text: &str) -> Option<RuleFields> {
        let rule = LayoutRule::parse(text)?.ok()?;
        let value = rule.value_text();
        // A length in another unit than the one beside the field keeps it.
        let value = value.strip_suffix(" m").filter(|_| rule.figure.unit() == LayoutUnit::Length).unwrap_or(value).to_string();
        Some(RuleFields { subject: subject_of(&rule).to_string(), figure: Some(rule.figure), comparison: rule.comparison, value })
    }

    /// The line they write, in its canonical form, or what is still missing or wrong.
    pub fn line(&self) -> Result<String, Unready> {
        let Some(figure) = self.figure else { return Err(Unready::Missing("Choose a figure")) };
        if self.value.trim().is_empty() {
            return Err(Unready::Missing(match figure.unit() {
                LayoutUnit::Area => "Type a value, such as 2000",
                LayoutUnit::Length => "Type a value, such as 1.8",
                LayoutUnit::Count => "Type a value, such as 0",
            }));
        }
        let text = format!("{}.{} {} {}", self.subject, figure.name(), self.comparison.written(), self.value.trim());
        match LayoutRule::parse(&text) {
            Some(Ok(rule)) if rule.figure == figure && subject_of(&rule) == self.subject => Ok(rule.text()),
            Some(Err(error)) => Err(Unready::Wrong(capitalised(&error.message))),
            _ => Err(Unready::Wrong(format!("`{}` can't be chosen here: write the line as text", self.subject))),
        }
    }

    /// Takes another subject, and lets go of a figure it doesn't have.
    pub fn choose_subject(&mut self, subject: String) {
        self.subject = subject;
        if self.figure.is_some_and(|figure| !figures_of(&self.subject).any(|has| has == figure)) {
            self.figure = None;
            self.value.clear();
        }
    }

    /// Takes a figure by its name: what is typed stays where it is in the same unit, and the
    /// comparison becomes the one the figure is mostly asked for with.
    pub fn choose(&mut self, name: &str) {
        let Some(figure) = figures_of(&self.subject).find(|figure| figure.name() == name) else { return };
        let before = self.figure.replace(figure);
        if before.is_none_or(|before| before.unit() != figure.unit()) {
            self.value.clear();
        }
        if before.is_none_or(|before| before.of_mu_class() != figure.of_mu_class()) {
            // A fixed size, and at most so much of everything else.
            self.comparison = if figure.of_mu_class() { Comparison::Equal } else { Comparison::AtMost };
        }
    }

    pub fn comparisons(&self) -> &'static [Comparison] {
        &COMPARISONS
    }

    /// The unit a bare number in the value's field has, shown beside it: none once the text says
    /// another, such as `1800 mm`.
    pub fn unit_beside(&self) -> &'static str {
        let bare = self.value.trim().chars().all(|c| c.is_ascii_digit() || c == '.');
        match self.figure.map(LayoutFigure::unit) {
            Some(LayoutUnit::Area) if bare => "m²",
            Some(LayoutUnit::Length) if bare => "m",
            _ => "",
        }
    }
}

fn subject_of(rule: &LayoutRule) -> &str {
    rule.mu_class.as_deref().unwrap_or(MODEL)
}

fn figures_of(subject: &str) -> impl Iterator<Item = LayoutFigure> {
    let of_mu_class = subject != MODEL;
    LayoutFigure::ALL.into_iter().filter(move |figure| figure.of_mu_class() == of_mu_class)
}

/// What a layout rule can be about: the model, then each MU class.
pub fn subjects(model: &Model) -> Vec<Entry> {
    let mu_classes = model.mu_classes();
    let names = crate::libraries::names_apart(model, &mu_classes);
    let classes = mu_classes.iter().zip(names).map(|(class, name)| Entry::shown(*class, name, "MU class, for the size of its MUs"));
    std::iter::once(Entry::new(MODEL, "all objects and the floor they take")).chain(classes).collect()
}

/// The figures of `subject`, as their list offers them.
pub fn offered(subject: &str) -> Vec<Entry> {
    figures_of(subject).map(|figure| Entry::new(figure.name(), says(figure))).collect()
}

// ---------- What a row says ----------

/// A layout rule in the columns of its table.
#[derive(Debug, Clone, PartialEq)]
pub struct SaidRule {
    /// `model` or an MU class.
    pub subject: String,
    pub figure: LayoutFigure,
    /// Such as "at most 2000 m²" or "equal to 1.8 m".
    pub expected: String,
}

impl SaidRule {
    pub fn of(text: &str) -> Option<SaidRule> {
        let rule = LayoutRule::parse(text)?.ok()?;
        let unit = if rule.figure.unit() == LayoutUnit::Area { " m²" } else { "" };
        Some(SaidRule { subject: subject_of(&rule).to_string(), figure: rule.figure, expected: format!("{} {}{unit}", in_words(rule.comparison), rule.value_text()) })
    }
}

/// What agreeing a rule asks of agents, as crabsim holds them to it.
pub fn binds(figure: LayoutFigure) -> &'static str {
    if figure.refused_at_once() {
        "An agent's change that breaks it is refused. You may still make one yourself."
    } else {
        "An agent may break it while it moves things, and is told after each change until it is met again."
    }
}

/// A layout rule being written or changed.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct RuleEdit {
    pub text: String,
    /// The fields that write the text, none while it is written as text.
    pub fields: Option<RuleFields>,
    pub source: String,
    pub assumptions: String,
}

impl RuleEdit {
    /// A new one, with nothing chosen yet.
    pub fn begin() -> RuleEdit {
        RuleEdit { fields: Some(RuleFields::default()), ..RuleEdit::default() }
    }

    /// An agreed rule as it is.
    pub fn of(line: &ExpectationLine) -> RuleEdit {
        RuleEdit { text: line.text.clone(), fields: RuleFields::of(&line.text), source: line.source.clone().unwrap_or_default(), assumptions: line.assumptions.clone().unwrap_or_default() }
    }
}

// ---------- As judged ----------

/// What crabsim found of a rule in the model as it was judged.
#[derive(Debug, Clone, PartialEq)]
pub struct Judged {
    /// The rule judged, which may have been changed since.
    text: String,
    pub verdict: Verdict,
    pub found: Option<String>,
    /// Why it isn't met, or can't be judged.
    pub why: Option<String>,
    /// For one not met, the objects that have to do with it, by name.
    pub objects: Arc<[String]>,
}

impl Judged {
    pub fn verdict_text(&self) -> (String, Tone) {
        let (words, tone) = match self.verdict {
            Verdict::Met => ("met", Tone::Met),
            Verdict::NotMet => ("not met", Tone::Bad),
            Verdict::Undecided | Verdict::Error => ("can't be judged", Tone::Bad),
        };
        (words.to_string(), tone)
    }
}

/// A rule by the waiting request that drafts it, none for an agreed one, and its id.
type RuleKey = (Option<String>, String);

/// Something to judge, away from the drawing thread.
pub struct Question {
    asked: u64,
    /// The hall the model stands in as the window has it, none where its layout isn't read or
    /// can't be, which `judge` then finds out from the file.
    hall: Option<Hall>,
    /// What the rule being written reads.
    reads: Option<(String, LayoutFigure)>,
}

/// What came of a [`Question`].
pub struct Answer {
    asked: u64,
    judged: HashMap<RuleKey, Judged>,
    reads: Option<((String, LayoutFigure), Option<String>)>,
}

impl Question {
    /// Judges the rules of `model`, one without problems, in the project `models`.
    pub fn judge(self, model: &Model, models: Option<&TreeFolder>) -> Answer {
        let layout = match self.hall {
            Some(hall) => Some(Layout { hall, ..Layout::default() }),
            None => models.and_then(|models| model.layout_in(models).ok().flatten()),
        };
        // What the rule being written reads is found as another rule's figure is.
        const READS: &str = "reads";
        let written = self.reads.as_ref().map(|(subject, figure)| {
            let limit = if figure.unit() == LayoutUnit::Length { "0 m" } else { "0" };
            let mut model = model.clone();
            model.expectations = vec![Expectation::new(READS, format!("{subject}.{} >= {limit}", figure.name()))];
            model.requests.clear();
            model.judge_layout_rules(layout.as_ref()).pop().and_then(|judgement| judgement.found)
        });
        let lines = model.lines();
        let judged = model.judge_layout_rules(layout.as_ref()).into_iter().map(|judgement| {
            let line = &lines[judgement.index];
            let request = match line.place {
                LinePlace::Agreed(_) => None,
                LinePlace::Draft { request, .. } => Some(model.requests[request].id.clone()),
            };
            let objects = judgement.objects.iter().filter_map(|&at| Some(model.instances.get(at)?.name.clone())).collect();
            let judged = Judged { text: line.expectation.text.clone(), verdict: judgement.verdict, found: judgement.found, why: judgement.why.as_deref().map(capitalised), objects };
            ((request, line.expectation.id.clone()), judged)
        });
        Answer { asked: self.asked, judged: judged.collect(), reads: self.reads.zip(written) }
    }
}

/// The open model's layout rules, as last judged.
#[derive(Debug, Clone, Default)]
pub struct Rules {
    /// The hash of the file they are of.
    of: Option<String>,
    /// The agreed ones, in the model's order.
    agreed: Vec<ExpectationLine>,
    /// Whether there are any, drafts of waiting requests included, and any about the hall.
    any: bool,
    about_the_hall: bool,
    hall: Option<Hall>,
    /// What the rule being written reads, asked for with the next question.
    reads: Option<(String, LayoutFigure)>,
    /// What was found of that in the model as it is.
    found: Option<((String, LayoutFigure), Option<String>)>,
    judged: HashMap<RuleKey, Judged>,
    /// Whether the model has no problems: rules are only judged then.
    sound: bool,
    /// Whether something changed since the last question.
    due: bool,
    questions: u64,
    asked: Option<Instant>,
}

impl Rules {
    /// Follows the open model, `of` telling one version of it from another, and the hall it
    /// stands in as the window has it, cheap where nothing changed. `sound` is whether it has no
    /// problems: with any, no rule has a verdict.
    pub fn follow(&mut self, of: Option<&str>, model: &Model, hall: Option<&Hall>, sound: bool) {
        if self.sound != sound {
            self.sound = sound;
            self.due = true;
        }
        if self.of.as_deref() != of {
            self.of = of.map(str::to_string);
            let rule = |line: &&Expectation| line.is_layout_rule();
            self.agreed = model
                .expectations
                .iter()
                .filter(rule)
                .map(|line| ExpectationLine { id: line.id.clone(), text: line.text.clone(), source: line.source.clone(), assumptions: line.assumptions.clone(), request: line.request.clone(), ..ExpectationLine::default() })
                .collect();
            let drafts = model.requests.iter().filter(|request| request.state == RequestState::Waiting).flat_map(|request| request.lines());
            let figures: Vec<LayoutFigure> = model.expectations.iter().chain(drafts).filter_map(|line| Some(LayoutRule::parse(&line.text)?.ok()?.figure)).collect();
            self.any = !figures.is_empty();
            self.about_the_hall = figures.contains(&LayoutFigure::OutOfPlace);
            self.due = true;
        }
        let about_the_hall = self.about_the_hall || self.reads.as_ref().is_some_and(|(_, figure)| *figure == LayoutFigure::OutOfPlace);
        if about_the_hall && self.hall.as_ref() != hall {
            self.hall = hall.cloned();
            self.due = true;
        }
        if !sound {
            self.judged.clear();
            self.found = None;
        }
    }

    /// The figure the rule being written reads now, none while none is chosen.
    pub fn read(&mut self, reads: Option<(String, LayoutFigure)>) {
        if self.reads != reads {
            self.due |= reads.is_some();
            self.reads = reads;
        }
    }

    /// What is to be judged now, if anything is: one question at a time.
    pub fn question(&mut self) -> Option<Question> {
        if !self.due || !self.sound || self.asked.is_some() || !(self.any || self.reads.is_some()) {
            return None;
        }
        self.due = false;
        self.questions += 1;
        self.asked = Some(Instant::now());
        Some(Question { asked: self.questions, hall: self.hall.clone(), reads: self.reads.clone() })
    }

    /// Takes in what was found. An answer to another model's question is let go.
    pub fn came(&mut self, answer: Answer) {
        if answer.asked != self.questions || self.asked.take().is_none() {
            return;
        }
        self.judged = answer.judged;
        self.found = answer.reads;
    }

    /// Another model opened: a question still out is about the last one.
    pub fn another_model(&mut self) {
        *self = Rules { questions: self.questions + 1, ..Rules::default() };
    }

    /// How long they have been judged for, if they are.
    pub fn asked_for(&self) -> Option<Duration> {
        Some(self.asked?.elapsed())
    }

    pub fn agreed(&self) -> &[ExpectationLine] {
        &self.agreed
    }

    /// The agreed rules with what was found of each, those not met first, in the model's order.
    pub fn rows(&self) -> Vec<(&ExpectationLine, Option<&Judged>)> {
        let mut rows: Vec<_> = self.agreed.iter().map(|line| (line, self.of_agreed(line))).collect();
        rows.sort_by_key(|(_, judged)| match judged.map(|judged| judged.verdict) {
            Some(Verdict::Met) => 2,
            None => 1,
            Some(_) => 0,
        });
        rows
    }

    /// What was found of an agreed rule, as it reads now.
    fn of_agreed(&self, line: &ExpectationLine) -> Option<&Judged> {
        self.judged.get(&(None, line.id.clone())).filter(|judged| judged.text == line.text)
    }

    /// What was found of a waiting request's draft.
    pub fn of_draft(&self, request: &str, draft: &ExpectationLine) -> Option<&Judged> {
        self.judged.get(&(Some(request.to_string()), draft.id.clone())).filter(|judged| judged.text == draft.text)
    }

    /// The agreed rules not met or that can't be judged.
    pub fn not_met(&self) -> impl Iterator<Item = (&ExpectationLine, &Judged)> {
        self.agreed.iter().filter_map(|line| Some((line, self.of_agreed(line)?))).filter(|(_, judged)| judged.verdict != Verdict::Met)
    }

    /// How many are met, such as "1 of 2 layout rules met", none without any.
    pub fn summary(&self) -> Option<(String, Tone)> {
        let count = self.agreed.len();
        let verdicts: Vec<Option<Verdict>> = self.agreed.iter().map(|line| self.of_agreed(line).map(|judged| judged.verdict)).collect();
        let met = verdicts.iter().filter(|verdict| **verdict == Some(Verdict::Met)).count();
        let tone = if met == count {
            Tone::Met
        } else if verdicts.iter().flatten().count() == met {
            Tone::Quiet
        } else {
            Tone::Bad
        };
        (count > 0).then(|| (format!("{met} of {count} layout rule{} met", if count == 1 { "" } else { "s" }), tone))
    }

    /// What `figure` of `subject` is in the model as it is, once found.
    pub fn now(&self, fields: &RuleFields) -> Option<&str> {
        let ((subject, figure), found) = self.found.as_ref()?;
        (*subject == fields.subject && Some(*figure) == fields.figure).then_some(found.as_deref()).flatten()
    }
}
