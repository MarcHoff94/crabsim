//! How the window names a figure: by its one name, the one an expectation, the results store and an
//! agent use (`crabsim::figures`, ADR 0045), wherever it shows one. What it means is a few words
//! beside the name in a list, and the glossary's whole sentence on hover. Plain Rust with no egui
//! types, so it is tested without a window.

use crabsim::figures::{Figure, Unit};
use crabsim_model::expect;

/// What a figure is in a few words, for a list, where each has one line.
pub fn says(figure: Figure) -> &'static str {
    use Figure::*;
    match figure {
        MusIn => "MUs that entered",
        MusOut => "MUs that left",
        WorkingShare => "time busy, or holding for a Buffer",
        BlockedShare => "time an MU ready to leave couldn't",
        IdleShare => "time with nothing to do",
        ReceivingShare => "time an MU was being handed over to it",
        LoadingShare => "time loading MUs",
        UnloadingShare => "time unloading MUs",
        FailedShare => "time failed or stopped",
        PausedShare => "time paused",
        WorkingFullShare => "time busy with no room for another MU",
        WorkingNotFullShare => "time busy with room for another MU",
        WorkingPartlyBlockedShare => "time busy while an MU couldn't leave",
        Failures => "how often it failed",
        Availability => "time it wasn't failed",
        ThroughputPerHour => "MUs an hour into it",
        MeanLeadTime => "time from a Source to it, on average",
        MeanMus => "MUs held on average",
        MinMus => "fewest MUs held",
        MaxMus => "most MUs held",
        MedianMus => "MUs held half the time or more",
        FullShare => "time at its limit",
        MusOnPlan => "MUs worked on as their plan says",
        MusOffPlan => "MUs worked on that were going elsewhere",
        MeanLengthTakenShare => "its length taken by MUs, on average",
        MaxLengthTakenShare => "most of its length taken by MUs",
        MeanCrossingTime => "time an MU takes to cross, on average",
        MaxCrossingTime => "longest an MU took to cross",
        SwitchingShare => "time turning MUs",
        MusOutFront => "MUs out by its front",
        MusOutBack => "MUs out by its back",
        MusOutLeft => "MUs out by its left",
        MusOutRight => "MUs out by its right",
        MeanCycleTime => "time from one indexing to the next, on average",
        MeanDwellTime => "time standing between indexings, on average",
        Mus => "MUs held",
        LeadTime => "each MU's time from a Source to it",
        State => "what it is doing",
        MuClass => "the MU's class",
        NextDestination => "where the MU goes next",
        PlanStep => "the MU's step, by its number",
        Step => "the MU's step, by its name",
        Orientation => "how the MU lies",
        Count => "how many Stations the class has",
        EmptyShare => "carriers carrying nothing, on average",
        Load => "MUs the MU carries",
        MuAttribute => "one of the MU's attributes",
        OwnAttribute => "one of its own attributes, as the run ends",
    }
}

/// What a figure means, as a sentence for a hover: the vocabulary's own words, which agents read.
pub fn meaning(figure: Figure) -> String {
    let meaning = figure.meaning();
    let mut letters = meaning.chars();
    let first = letters.next().map(|first| first.to_uppercase().collect::<String>()).unwrap_or_default();
    format!("{first}{}.", letters.as_str())
}

/// The longest a line of a column's header gets before it goes on under itself, in characters.
const HEADER: usize = 13;

/// A figure's name as a column's header has it: broken after a `_` into lines, so that a column of
/// percentages isn't as wide as `working_partly_blocked_share`. Read across the lines it is the
/// name.
pub fn header(figure: Figure) -> String {
    let mut lines: Vec<String> = Vec::new();
    for part in figure.name().split_inclusive('_') {
        match lines.last_mut() {
            Some(line) if line.len() + part.len() <= HEADER => line.push_str(part),
            _ => lines.push(part.to_string()),
        }
    }
    lines.join("\n")
}

/// The figures an object made from the built-in class `built_in` has that a run measures, those its
/// window shows first, in the window's order.
pub fn of_object(built_in: &str) -> Vec<Figure> {
    let first = expect::kind_of(built_in).map(shown).unwrap_or_default();
    let has = |figure: &Figure| expect::has_figure(built_in, *figure) && !matches!(figure, Figure::Count);
    let others = Figure::ALL.into_iter().filter(|figure| !first.contains(figure));
    first.iter().copied().chain(others).filter(has).collect()
}

/// The figures an object's window shows for a kind of object, in its order. Some show only once
/// they say something, such as `receiving_share` for a Station a conveyor hands MUs to.
pub fn shown(kind: crabsim::ObjectKind) -> &'static [Figure] {
    use Figure::*;
    match kind {
        // A Source only makes MUs and waits to pass them on, and a Drain only takes them in, so
        // their other shares of time would always read 0 % or 100 %.
        crabsim::ObjectKind::Source => &[MusOut, BlockedShare, FailedShare, PausedShare, Failures, Availability],
        // The rate stands above the count: "at least 60" of the count is met by any long run
        // (Marcus, 2026-12-28).
        crabsim::ObjectKind::Drain => &[ThroughputPerHour, MusIn, MeanLeadTime, ReceivingShare, FailedShare, PausedShare, Failures, Availability],
        crabsim::ObjectKind::Station => &[
            MusIn, MusOut, WorkingShare, WorkingFullShare, WorkingNotFullShare, WorkingPartlyBlockedShare, LoadingShare, UnloadingShare, BlockedShare, IdleShare,
            ReceivingShare, MeanCycleTime, MeanDwellTime, MusOnPlan, MusOffPlan, FailedShare, PausedShare, Failures, Availability,
        ],
        // A Buffer does no work, so it shows how full it was instead.
        crabsim::ObjectKind::Buffer => &[
            MusIn, MusOut, WorkingShare, BlockedShare, IdleShare, MaxMus, MinMus, MeanMus, MedianMus, FullShare, ReceivingShare, FailedShare, PausedShare, Failures,
            Availability,
        ],
        crabsim::ObjectKind::Conveyor => &[
            MusIn, MusOut, WorkingShare, WorkingFullShare, WorkingNotFullShare, WorkingPartlyBlockedShare, BlockedShare, IdleShare, MaxMus, MeanMus, MedianMus,
            MeanLengthTakenShare, MaxLengthTakenShare, MeanCrossingTime, MaxCrossingTime, FailedShare, PausedShare, Failures, Availability,
        ],
        // One MU at a time: busy is all full, switching and releasing part of it.
        crabsim::ObjectKind::CrossConveyor => &[
            MusIn, MusOut, WorkingShare, SwitchingShare, BlockedShare, IdleShare, MusOutFront, MusOutBack, MusOutLeft, MusOutRight, MeanCrossingTime, FailedShare,
            PausedShare, Failures, Availability,
        ],
        // It holds values, no MUs, and has no statistics.
        crabsim::ObjectKind::Table => &[],
    }
}

/// Whether a figure is part of the one shown above it, so its row is set in: the three parts of
/// `working_share`, and `switching_share`.
pub fn is_part(figure: Figure) -> bool {
    matches!(figure, Figure::WorkingFullShare | Figure::WorkingNotFullShare | Figure::WorkingPartlyBlockedShare | Figure::SwitchingShare)
}

/// A figure's value as the window writes it: "62.5 %", "41.7 an hour", "00:03:12", "12".
pub fn value_text(figure: Figure, value: f64) -> String {
    match figure.unit() {
        Unit::Share => share(value),
        Unit::PerHour => format!("{value:.1} an hour"),
        Unit::Time => crabsim::time::format_time_exact(crabsim::SimTime::from_secs_f64(value.max(0.0))),
        Unit::Mus => format!("{value:.1}"),
        Unit::Count | Unit::State | Unit::Name => format!("{value:.0}"),
    }
}

/// A share from 0 to 1, as "62.5 %".
pub fn share(share: f64) -> String {
    format!("{:.1} %", share * 100.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_header_is_the_figure_s_name_in_short_lines() {
        for figure in Figure::ALL {
            let header = header(figure);
            assert_eq!(header.replace('\n', ""), figure.name());
            assert!(header.lines().all(|line| line.len() <= HEADER), "{header}");
        }
        assert_eq!(super::header(Figure::WorkingPartlyBlockedShare), "working_\npartly_\nblocked_share");
    }

    #[test]
    fn an_object_s_figures_begin_with_those_its_window_shows() {
        let station = of_object("Station");
        assert_eq!(station[..3], [Figure::MusIn, Figure::MusOut, Figure::WorkingShare]);
        assert!(station.contains(&Figure::Mus) && !station.contains(&Figure::MeanCycleTime), "only an Indexing table indexes: {station:?}");
        assert!(of_object("IndexingTable").contains(&Figure::MeanCycleTime));
        for built_in in crate::stored::EVERY_OBJECT {
            let figures = of_object(built_in);
            let all: Vec<Figure> = Figure::ALL.into_iter().filter(|figure| expect::has_figure(built_in, *figure) && *figure != Figure::Count).collect();
            assert_eq!(figures.len(), all.len(), "{built_in}: each once");
            assert!(all.iter().all(|figure| figures.contains(figure)), "{built_in}");
        }
    }

    #[test]
    fn a_list_s_words_are_short_and_a_hover_is_a_sentence() {
        for figure in Figure::ALL {
            assert!(says(figure).len() <= 48, "{}: {}", figure.name(), says(figure));
            let meaning = meaning(figure);
            assert!(meaning.ends_with('.') && !meaning.ends_with(".."), "{meaning}");
        }
    }
}
