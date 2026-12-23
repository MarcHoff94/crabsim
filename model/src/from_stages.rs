//! Converting a model checked in stages, as files of format version 3 have them, to one checked
//! in scenarios (ADR 0043, spec issue 386): what was agreed stays agreed, each line counting in a
//! scenario with the settings it was checked with.

use crate::agree::Settings;
use crate::scenario::{Scenario, WITHOUT_BREAKDOWNS, WITH_BREAKDOWNS};
use crate::{CheckStage, Expectation, Model, RequestState, RunSettings, Stages};
use crabsim::time::format_time_exact;
use crabsim::SimTime;

impl Model {
    /// Turns the stages into scenarios: verification into "Without breakdowns" and validation
    /// into "With breakdowns", which a model gets even with no line in them. Lines checked with
    /// other settings than their stage's first count in a scenario of their own, named by what
    /// differs, such as "With breakdowns, 5 days". An answered request's drafts are its record
    /// and stay as they were.
    pub(crate) fn turn_stages_into_scenarios(&mut self) {
        let stages = std::mem::take(&mut self.stages);
        let random = self.can_break_down();
        // Code may draw random numbers, so its runs differ with nothing breaking down.
        let all_the_same = !random && !self.has_code();
        for (stage, name) in [(CheckStage::Verification, WITHOUT_BREAKDOWNS), (CheckStage::Validation, WITH_BREAKDOWNS)] {
            // The settings its lines are checked with, in the order first met, and whether a file
            // gave the number of runs.
            let mut groups: Vec<(Settings, bool)> = Vec::new();
            for line in self.judged_lines().filter(|line| line.stage == stage) {
                let given = line.run.observations.or(stages.of(stage).observations).is_some();
                let settings = line.run.over(stages.settings(stage));
                match groups.iter_mut().find(|(known, _)| *known == settings) {
                    Some((_, known)) => *known |= given,
                    None => groups.push((settings, given)),
                }
            }
            let kind = || if stage == CheckStage::Verification { Scenario::without_breakdowns() } else { Scenario { name: WITH_BREAKDOWNS.into(), ..Scenario::default() } };
            if groups.is_empty() {
                self.scenarios.push(Scenario { run: *stages.of(stage), ..kind() });
                continue;
            }
            let first = groups[0].0;
            let names: Vec<String> = groups.iter().map(|(settings, _)| named(name, first, *settings)).collect();
            for ((settings, given), name) in groups.iter().zip(&names) {
                // Ten runs were validation's default, and are a scenario's where something breaks
                // down. Where nothing does they were all the same, and one says as much.
                let default = if stage == CheckStage::Verification || all_the_same { settings.observations == 1 || !given } else { settings.observations == 10 && !given && random };
                let run = RunSettings {
                    length: Some(settings.length),
                    warm_up: Some(settings.warm_up).filter(|&warm_up| warm_up > SimTime::ZERO),
                    observations: (!default).then_some(settings.observations),
                };
                self.scenarios.push(Scenario { name: name.clone(), run, ..kind() });
            }
            for line in self.judged_lines_mut().filter(|line| line.stage == stage && line.scenarios.is_empty()) {
                let settings = line.run.over(stages.settings(stage));
                let at = groups.iter().position(|(known, _)| *known == settings).expect("every line's settings have a group");
                line.scenarios = vec![names[at].clone()];
            }
        }
        for line in self.judged_lines_mut() {
            line.stage = CheckStage::default();
            line.run = RunSettings::default();
        }
        debug_assert_eq!(self.stages, Stages::default());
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
