//! Converting a model checked in stages, as files of format version 3 have them, to one checked
//! in scenarios (ADR 0043, spec issue 386): what was agreed stays agreed, each line counting in a
//! scenario with the settings it was checked with.

use crate::agree::Settings;
use crate::scenario::{Scenario, WITHOUT_BREAKDOWNS, WITH_BREAKDOWNS};
use crate::{Expectation, Model, RequestState, RunSettings};
use crabsim::time::format_time_exact;
use crabsim::SimTime;

/// Which stage a line of a file older than scenarios belongs to, verification or validation, and
/// what of its check it gave itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct InStage {
    pub validation: bool,
    pub run: RunSettings,
}

impl InStage {
    /// The stage's name.
    pub fn stage(&self) -> &'static str {
        if self.validation { "validation" } else { "verification" }
    }
}

/// How each stage was checked, as an older file gives it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Stages {
    pub verification: RunSettings,
    pub validation: RunSettings,
}

impl Stages {
    fn of(&self, validation: bool) -> &RunSettings {
        if validation { &self.validation } else { &self.verification }
    }

    /// How a line was checked: as it said itself, then its stage, then the default, a day after
    /// no warm-up, once for verification, which had no breakdowns, and ten times for validation.
    pub(crate) fn settings(&self, line: &InStage) -> Settings {
        let default = Settings { length: SimTime::from_secs(86_400), warm_up: SimTime::ZERO, observations: if line.validation { 10 } else { 1 } };
        line.run.over(self.of(line.validation).over(default))
    }
}

impl Model {
    /// Turns the stages into scenarios: verification into "Without breakdowns" and validation
    /// into "With breakdowns", which a model gets even with no line in them. Lines checked with
    /// other settings than their stage's first count in a scenario of their own, named by what
    /// differs, such as "With breakdowns, 5 days". An answered request's drafts are its record
    /// and stay as they were, and a layout rule counts in no scenario.
    pub(crate) fn turn_stages_into_scenarios(&mut self, stages: &Stages) {
        let random = self.can_break_down();
        // Code may draw random numbers, so its runs differ with nothing breaking down.
        let all_the_same = !random && !self.has_code();
        for (validation, name) in [(false, WITHOUT_BREAKDOWNS), (true, WITH_BREAKDOWNS)] {
            // The settings its lines are checked with, in the order first met, and whether a file
            // gave the number of runs.
            let mut groups: Vec<(Settings, bool)> = Vec::new();
            for line in self.judged_lines().filter(|line| !line.is_layout_rule()).map(|line| line.in_stage.unwrap_or_default()).filter(|line| line.validation == validation) {
                let given = line.run.observations.or(stages.of(validation).observations).is_some();
                let settings = stages.settings(&line);
                match groups.iter_mut().find(|(known, _)| *known == settings) {
                    Some((_, known)) => *known |= given,
                    None => groups.push((settings, given)),
                }
            }
            let kind = || if validation { Scenario { name: WITH_BREAKDOWNS.into(), ..Scenario::default() } } else { Scenario::without_breakdowns() };
            if groups.is_empty() {
                self.scenarios.push(Scenario { run: *stages.of(validation), ..kind() });
                continue;
            }
            let first = groups[0].0;
            let names: Vec<String> = groups.iter().map(|(settings, _)| named(name, first, *settings)).collect();
            for ((settings, given), name) in groups.iter().zip(&names) {
                // Ten runs were validation's default, and are a scenario's where something breaks
                // down. Where nothing does they were all the same, and one says as much.
                let default = if !validation || all_the_same { settings.observations == 1 || !given } else { settings.observations == 10 && !given && random };
                let run = RunSettings {
                    length: Some(settings.length),
                    warm_up: Some(settings.warm_up).filter(|&warm_up| warm_up > SimTime::ZERO),
                    observations: (!default).then_some(settings.observations),
                };
                self.scenarios.push(Scenario { name: name.clone(), run, ..kind() });
            }
            for line in self.judged_lines_mut().filter(|line| line.scenarios.is_empty() && !line.is_layout_rule()) {
                let in_stage = line.in_stage.unwrap_or_default();
                if in_stage.validation != validation {
                    continue;
                }
                let settings = stages.settings(&in_stage);
                let at = groups.iter().position(|(known, _)| *known == settings).expect("every line's settings have a group");
                line.scenarios = vec![names[at].clone()];
            }
        }
        for line in self.judged_lines_mut() {
            line.in_stage = None;
        }
    }

    /// The agreed lines and the drafts of waiting requests, as `lines` gives them.
    fn judged_lines(&self) -> impl Iterator<Item = &Expectation> {
        self.expectations.iter().chain(self.requests.iter().filter(|request| request.state == RequestState::Waiting).flat_map(|request| request.lines()))
    }

    fn judged_lines_mut(&mut self) -> impl Iterator<Item = &mut Expectation> {
        let drafts = self.requests.iter_mut().filter(|request| request.state == RequestState::Waiting).flat_map(|request| request.drafts.iter_mut().filter_map(|draft| draft.line.as_mut()));
        self.expectations.iter_mut().chain(drafts)
    }
}

/// `name`, with what `settings` has other than `first`, which no other settings differ from it by.
fn named(name: &str, first: Settings, settings: Settings) -> String {
    let mut parts = vec![name.to_string()];
    if settings.length != first.length {
        parts.push(in_words(settings.length));
    }
    if settings.warm_up != first.warm_up {
        parts.push(if settings.warm_up == SimTime::ZERO { "no warm-up".into() } else { format!("{} warm-up", in_words(settings.warm_up)) });
    }
    if settings.observations != first.observations {
        parts.push(if settings.observations == 1 { "1 run".into() } else { format!("{} runs", settings.observations) });
    }
    parts.join(", ")
}

/// A time in the largest unit it is a whole number of, `5 days` or `36 hours`, or as the window
/// writes it.
fn in_words(time: SimTime) -> String {
    let millis = time.as_millis();
    for (unit, length) in [("day", 86_400_000), ("hour", 3_600_000), ("minute", 60_000), ("second", 1_000)] {
        if millis > 0 && millis.is_multiple_of(length) {
            let count = millis / length;
            return format!("{count} {unit}{}", if count == 1 { "" } else { "s" });
        }
    }
    format_time_exact(time)
}
