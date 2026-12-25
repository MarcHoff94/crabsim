//! Finding a layout's hall in one of its drawings (ADR 0046, spec issue 416, L11): the user ticks
//! the layers that show the walls, the pillars and the areas kept clear, `read_drawing` says what
//! is in them, and the canvas shows the hall as it would be until the user takes it or not.
//! Nothing is saved before that. A layout's `Layouts` holds the one under way and asks for it away
//! from the drawing thread. Plain Rust with no egui or Bevy types.

use crate::hall;
use crate::status::capitalised;
use crabsim_catalogue::Catalogue;
use crabsim_model::hall::{KeepClear, Pillars};
use crabsim_model::{load_layout, Drawing, Hall};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::panic::AssertUnwindSafe;
use std::time::{Duration, Instant};

/// How many areas are named in what was found, and how many sizes of pillars.
const NAMED: usize = 3;

/// What a layer is taken for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shows {
    Walls,
    Pillars,
    KeepClear,
}

impl Shows {
    pub const ALL: [Shows; 3] = [Shows::Walls, Shows::Pillars, Shows::KeepClear];

    /// The head of its column.
    pub fn name(self) -> &'static str {
        match self {
            Shows::Walls => "Walls",
            Shows::Pillars => "Pillars",
            Shows::KeepClear => "Areas",
        }
    }

    pub fn about(self) -> &'static str {
        match self {
            Shows::Walls => "The hall's walls: the outline is the inside of what they close around.",
            Shows::Pillars => "Pillars: each closed shape from 40 mm to 3 m wide is one.",
            Shows::KeepClear => "Areas kept clear, such as aisles: each closed shape is one, named by the text in it.",
        }
    }

    /// What `read_drawing` calls it.
    fn input(self) -> &'static str {
        match self {
            Shows::Walls => "walls",
            Shows::Pillars => "pillars",
            Shows::KeepClear => "keep_clear",
        }
    }
}

/// The layers ticked for each of `Shows::ALL`.
type Ticked = [Vec<String>; 3];

/// What a layer holds, in words.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Holds {
    /// What tells it from the others, such as `15 of 0.5 × 0.5 m`.
    pub short: String,
    /// All that is known of it, a line each.
    pub all: Vec<String>,
}

/// The hall found in the layers ticked, only the parts asked for.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Found {
    pub hall: Hall,
    /// What was guessed or left out, in sentences.
    pub notes: Vec<String>,
}

/// What an answer goes by: the drawing, where it lies in its layout, and which reading of its file.
#[derive(Debug, Clone, PartialEq)]
struct Basis {
    drawing: Drawing,
    reading: u64,
}

/// What is asked of the drawing: what its layers hold, or the hall in those ticked.
#[derive(Debug, Clone, PartialEq)]
pub struct Question {
    /// The layout, by its path.
    path: String,
    basis: Basis,
    ticked: Ticked,
}

impl Question {
    fn about_layers(&self) -> bool {
        self.ticked.iter().all(Vec::is_empty)
    }
}

/// What came of a question.
pub enum Read {
    Layers(Result<HashMap<String, Holds>, String>),
    Hall(Result<Found, String>),
}

/// Finding the hall in a drawing, as far as it is.
#[derive(Debug, Clone)]
pub struct Finding {
    /// The drawing's file.
    pub file: String,
    ticked: Ticked,
    holds: Option<(Basis, Result<HashMap<String, Holds>, String>)>,
    found: Option<(Question, Result<Found, String>)>,
    /// The question being answered, since when.
    asked: Option<(Question, Instant)>,
    /// What would be asked now, none while the drawing is being changed.
    wanted: Option<Question>,
    /// The hall's own pillars and areas stay beside those found.
    keep: bool,
    /// The layer the pointer is on, which the canvas shows alone.
    pub(crate) pointed: Option<String>,
    /// The hall as it would be.
    pub(crate) foreseen: Option<Hall>,
}

/// Layers are one whatever their capitals.
fn key(layer: &str) -> String {
    layer.trim().to_lowercase()
}

impl Finding {
    pub(crate) fn new(file: &str) -> Finding {
        Finding { file: file.to_string(), ticked: Ticked::default(), holds: None, found: None, asked: None, wanted: None, keep: false, pointed: None, foreseen: None }
    }

    pub fn is_ticked(&self, layer: &str, shows: Shows) -> bool {
        self.ticked[shows as usize].iter().any(|ticked| key(ticked) == key(layer))
    }

    pub(crate) fn tick(&mut self, layer: &str, shows: Shows, on: bool) {
        let ticked = &mut self.ticked[shows as usize];
        ticked.retain(|ticked| key(ticked) != key(layer));
        if on {
            ticked.push(layer.to_string());
        }
        if let Some(wanted) = &mut self.wanted {
            wanted.ticked = self.ticked.clone();
        }
        if self.nothing_ticked() {
            self.found = None;
        }
    }

    pub fn nothing_ticked(&self) -> bool {
        self.ticked.iter().all(Vec::is_empty)
    }

    /// What a layer holds, once that is known.
    pub fn holds(&self, layer: &str) -> Option<&Holds> {
        self.holds.as_ref()?.1.as_ref().ok()?.get(&key(layer))
    }

    /// Why what the layers hold can't be told.
    pub fn holds_problem(&self) -> Option<&str> {
        self.holds.as_ref()?.1.as_ref().err().map(String::as_str)
    }

    /// What was found, in the layers ticked last or, until that is known, before.
    pub fn found(&self) -> Option<Result<&Found, &str>> {
        Some(self.found.as_ref()?.1.as_ref().map_err(String::as_str))
    }

    /// How long the answer about the layers as they are ticked now has been worked out for, none
    /// once it is there.
    pub fn looking(&self) -> Option<Duration> {
        let answered = self.found.as_ref().is_some_and(|(question, _)| Some(question) == self.wanted.as_ref());
        let waits = !self.nothing_ticked() && !answered;
        waits.then(|| self.asked.as_ref().map_or(Duration::ZERO, |(_, since)| since.elapsed()))
    }

    /// Whether what was found can be taken into the hall: some of it is there, and it is what the
    /// layers ticked now give.
    pub fn can_be_used(&self) -> bool {
        self.looking().is_none() && self.found().is_some_and(|found| found.is_ok_and(|found| !found.hall.is_empty()))
    }

    /// Whether the hall's own pillars and areas stay beside those found.
    pub fn keeps(&self) -> bool {
        self.keep
    }

    pub(crate) fn set_keep(&mut self, keep: bool) {
        self.keep = keep;
    }

    /// The drawing is being changed, so that nothing found in it counts until it is saved.
    pub(crate) fn waits_for_the_drawing(&mut self) {
        self.wanted = None;
    }

    /// What is to be asked next, of the drawing as its layout's file has it: `layers` are those it
    /// has, and `reading` counts how often its file was read.
    pub(crate) fn next(&mut self, path: &str, drawing: &Drawing, reading: u64, layers: impl Iterator<Item = String>) -> Option<Question> {
        // How it shows changes nothing of what is in it.
        let basis = Basis { drawing: Drawing { strength: 1.0, layers_off: Vec::new(), ..drawing.clone() }, reading };
        if self.wanted.as_ref().is_none_or(|wanted| wanted.basis.reading != reading) {
            // A layer that a newer version of the file hasn't any more isn't ticked any more.
            let there: HashSet<String> = layers.map(|layer| key(&layer)).collect();
            self.ticked.iter_mut().for_each(|ticked| ticked.retain(|layer| there.contains(&key(layer))));
            if self.nothing_ticked() {
                self.found = None;
            }
        }
        let question = Question { path: path.to_string(), basis, ticked: self.ticked.clone() };
        self.wanted = Some(question.clone());
        if self.asked.is_some() {
            return None;
        }
        let next = if !question.about_layers() && self.found.as_ref().is_none_or(|(answered, _)| *answered != question) {
            question
        } else if self.holds.as_ref().is_none_or(|(answered, _)| *answered != question.basis) {
            Question { ticked: Ticked::default(), ..question }
        } else {
            return None;
        };
        self.asked = Some((next.clone(), Instant::now()));
        Some(next)
    }

    /// Takes in what came of `question`. Whether it was the one asked.
    pub(crate) fn came(&mut self, question: Question, read: Read) -> bool {
        if self.asked.take_if(|(asked, _)| *asked == question).is_none() {
            return false;
        }
        match read {
            Read::Layers(holds) => self.holds = Some((question.basis, holds)),
            // All were unticked meanwhile.
            Read::Hall(_) if self.nothing_ticked() => {}
            Read::Hall(found) => self.found = Some((question, found)),
        }
        true
    }

    /// Works out the hall as it would be, from the one there is.
    pub(crate) fn foresee(&mut self, there: &Hall) {
        self.foreseen = self.found().and_then(Result::ok).filter(|found| !found.hall.is_empty()).map(|found| with(there, &found.hall, self.keep));
    }

    /// Which of the hall's own parts would go, in words, and whether some could stay beside what
    /// was found.
    pub fn replaces(&self, there: &Hall) -> (Vec<String>, bool) {
        let Some(Ok(found)) = self.found() else { return (Vec::new(), false) };
        let mut gone = Vec::new();
        if !found.hall.outline.is_empty() && !there.outline.is_empty() && found.hall.outline != there.outline {
            gone.push("the outline".to_string());
        }
        let pillars = count_pillars(there);
        if !found.hall.pillars.is_empty() && pillars > 0 {
            gone.push(format!("{pillars} pillar{}", plural(pillars)));
        }
        let areas = there.keep_clear.len();
        if !found.hall.keep_clear.is_empty() && areas > 0 {
            gone.push(format!("{areas} area{}", plural(areas)));
        }
        let can_stay = !found.hall.pillars.is_empty() && pillars > 0 || !found.hall.keep_clear.is_empty() && areas > 0;
        if self.keep {
            gone.retain(|part| part == "the outline");
        }
        (gone, can_stay)
    }
}

fn plural(count: usize) -> &'static str {
    if count == 1 { "" } else { "s" }
}

fn count_pillars(hall: &Hall) -> usize {
    hall.pillars.iter().map(hall::count).sum()
}

/// The hall `there` with the parts found in place of its own, or with `keep` its own pillars and
/// areas beside them. A drawing seen from above has no heights, so a pillar or area that is there
/// already keeps its own.
fn with(there: &Hall, found: &Hall, keep: bool) -> Hall {
    let mut hall = there.clone();
    if !found.outline.is_empty() {
        hall.outline = found.outline.clone();
    }
    if !found.pillars.is_empty() {
        let known: HashMap<[u64; 9], &Pillars> = there.pillars.iter().map(|pillars| (place_and_size(pillars), pillars)).collect();
        let new = found.pillars.iter().map(|pillars| (*pillars, known.get(&place_and_size(pillars))));
        if keep {
            hall.pillars.extend(new.filter(|(_, known)| known.is_none()).map(|(pillars, _)| pillars));
        } else {
            hall.pillars = new.map(|(pillars, known)| known.map_or(pillars, |known| **known)).collect();
        }
    }
    if !found.keep_clear.is_empty() {
        let known: HashMap<&str, &KeepClear> = there.keep_clear.iter().map(|area| (area.name.as_str(), area)).collect();
        let mut new = Vec::new();
        for area in &found.keep_clear {
            let same = known.get(area.name.as_str());
            if keep && same.is_some_and(|same| same.area == area.area) {
                continue;
            }
            new.push(KeepClear { up_to: same.and_then(|same| same.up_to), ..area.clone() });
        }
        if keep {
            let mut taken: HashSet<String> = there.keep_clear.iter().chain(&new).map(|area| area.name.clone()).collect();
            for area in &mut new {
                if known.contains_key(area.name.as_str()) {
                    let name = (2..).map(|number| format!("{} {number}", area.name)).find(|name| !taken.contains(name)).expect("some number is free");
                    taken.insert(name.clone());
                    // Another area than the one of that name.
                    (area.name, area.up_to) = (name, None);
                }
            }
            hall.keep_clear.extend(new);
        } else {
            hall.keep_clear = new;
        }
    }
    hall
}

/// Where pillars stand and how thick they are, to tell the same ones by.
fn place_and_size(pillars: &Pillars) -> [u64; 9] {
    use crabsim_model::hall::PillarPlace;
    let (grid, a, b, c) = match pillars.place {
        PillarPlace::At(at) => (0.0, at, at, at),
        PillarPlace::Grid { every, from, to } => (1.0, every, from, to),
    };
    [grid, pillars.size.x, pillars.size.y, a.x, a.y, b.x, b.y, c.x, c.y].map(|number| (number + 0.0).to_bits())
}

/// What was found of each part, in words.
pub fn words(found: &Hall) -> Vec<(Shows, String)> {
    let mut words = Vec::new();
    let size = |corners: &[crabsim_model::layout::Point]| hall::around(corners.iter().copied()).map(|rect| hall::size(rect.max.x - rect.min.x, rect.max.y - rect.min.y)).unwrap_or_default();
    if !found.outline.is_empty() {
        let corners = if hall::rectangle(&found.outline).is_some() { String::new() } else { format!(", {} corners", found.outline.len()) };
        words.push((Shows::Walls, format!("Outline of {} m{corners}", size(&found.outline))));
    }
    let pillars = count_pillars(found);
    if pillars > 0 {
        let mut sizes: BTreeMap<String, usize> = BTreeMap::new();
        found.pillars.iter().for_each(|pillars| *sizes.entry(hall::size(pillars.size.x, pillars.size.y)).or_default() += hall::count(pillars));
        let mut sizes: Vec<(String, usize)> = sizes.into_iter().collect();
        sizes.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
        let sizes = match sizes.as_slice() {
            [(one, _)] => format!(" of {one} m"),
            many => {
                let named: Vec<String> = many.iter().take(NAMED).map(|(size, count)| format!("{count} of {size} m")).collect();
                let more = if many.len() > NAMED { ", and other sizes" } else { "" };
                format!(": {}{more}", named.join(", "))
            }
        };
        words.push((Shows::Pillars, format!("{pillars} pillar{}{sizes}", plural(pillars))));
    }
    let areas = found.keep_clear.len();
    if areas > 0 {
        let named: Vec<&str> = found.keep_clear.iter().take(NAMED).map(|area| area.name.as_str()).collect();
        let more = if areas > NAMED { format!(" and {} more", areas - NAMED) } else { String::new() };
        words.push((Shows::KeepClear, format!("{areas} area{} kept clear: {}{more}", plural(areas), named.join(", "))));
    }
    words
}

/// Asks the catalogue: the whole DXF is read, up to half a second for a very large one.
pub(crate) fn read(catalogue: &Catalogue, question: &Question) -> Read {
    let mut input = json!({ "path": question.path, "file": question.basis.drawing.file });
    for shows in Shows::ALL {
        input[shows.input()] = json!(question.ticked[shows as usize]);
    }
    // An answer always comes, or the window would wait for one for good.
    let read = std::panic::catch_unwind(AssertUnwindSafe(|| catalogue.call("read_drawing", input).map_err(|error| sentence(&error.to_string()))));
    let read = read.unwrap_or_else(|_| Err("Reading it broke off, by an error in crabsim.".to_string()));
    if question.about_layers() {
        Read::Layers(read.map(|read| read["layers"].as_array().into_iter().flatten().map(|layer| (key(layer["name"].as_str().unwrap_or_default()), holds(layer))).collect()))
    } else {
        Read::Hall(read.and_then(|read| found(&read)))
    }
}

fn found(read: &Value) -> Result<Found, String> {
    // As a layout that holds nothing else.
    let layout = load_layout(&json!({ "layout_version": 1, "hall": read["hall"] }).to_string());
    let hall = layout.map_err(|problems| problems.first().map_or_else(String::new, |problem| sentence(&problem.message)))?.hall;
    Ok(Found { hall, notes: read["notes"].as_array().into_iter().flatten().filter_map(Value::as_str).map(note).collect() })
}

/// A note as a sentence, the part of the hall it is about called as the window calls it.
fn note(note: &str) -> String {
    match note.strip_prefix("keep_clear: ") {
        Some(rest) => sentence(&format!("areas: {rest}")),
        None => sentence(note),
    }
}

fn sentence(words: &str) -> String {
    // crabsim's own name is small everywhere.
    let words = if words.starts_with("crabsim") { words.to_string() } else { capitalised(words) };
    if words.ends_with('.') { words } else { format!("{words}.") }
}

/// What `read_drawing` says a layer holds, in words.
fn holds(layer: &Value) -> Holds {
    let list = |name: &str| layer[name].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect::<Vec<_>>();
    let mut kinds: Vec<(&str, u64)> = layer["holds"].as_object().into_iter().flatten().map(|(kind, count)| (kind.as_str(), count.as_u64().unwrap_or_default())).collect();
    kinds.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
    let kinds: Vec<String> = kinds.iter().map(|(kind, count)| counted(kind, *count)).collect();
    // Such as `0.5 x 0.5 (24)`.
    let sizes: Vec<String> = list("sizes").iter().filter_map(|size| size.rsplit_once(" (")).map(|(size, count)| format!("{} of {} m", count.trim_end_matches(')'), size.replace(" x ", " \u{d7} "))).collect();
    let short = match sizes.as_slice() {
        [] => kinds.iter().take(2).cloned().collect::<Vec<_>>().join(", "),
        [one] => one.clone(),
        [one, ..] => format!("{one}, \u{2026}"),
    };
    let mut all = vec![format!("Holds {}.", kinds.join(", "))];
    let mut line = |what: &str, words: Vec<String>| {
        if !words.is_empty() {
            all.push(format!("{what}: {}.", words.join(", ")));
        }
    };
    line("Closed shapes", sizes);
    line("Blocks", list("blocks"));
    line("Texts", list("texts"));
    Holds { short, all }
}

/// So many of a kind, such as `3 closed polylines`, without `read_drawing`'s word on what is
/// closed, which the sizes say here.
fn counted(kind: &str, count: u64) -> String {
    let kind = kind.trim_end_matches(" (closed)");
    let ending = match kind {
        _ if count == 1 => "",
        "hatch" | "mesh" => "es",
        _ => "s",
    };
    format!("{count} {kind}{ending}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hall(json: &str) -> Hall {
        load_layout(&format!(r#"{{ "layout_version": 1, "hall": {json} }}"#)).unwrap().hall
    }

    #[test]
    fn what_is_found_takes_the_place_of_the_same_part_only() {
        let there = hall(
            r#"{ "outline": [[0, 0], [10, 0], [10, 10], [0, 10]], "clearance": 0.5,
            "pillars": [{ "size": [0.5, 0.5], "at": [2, 2], "height": 3 }, { "size": [0.5, 0.5], "at": [8, 8] }],
            "keep_clear": [{ "name": "Aisle", "area": [[0, 4], [10, 4], [10, 6], [0, 6]], "up_to": 4 }] }"#,
        );
        let pillars = hall(r#"{ "pillars": [{ "size": [0.5, 0.5], "at": [2, 2] }, { "size": [0.4, 0.4], "at": [5, 5] }] }"#);
        let replaced = with(&there, &pillars, false);
        assert_eq!(replaced.pillars.iter().map(|pillars| pillars.height).collect::<Vec<_>>(), [Some(3.0), None], "one that is there already keeps its height");
        assert_eq!((&replaced.outline, &replaced.keep_clear, replaced.clearance), (&there.outline, &there.keep_clear, 0.5));
        let beside = with(&there, &pillars, true);
        assert_eq!(beside.pillars.len(), 3, "and isn't there twice");

        let areas = hall(r#"{ "keep_clear": [{ "name": "Aisle", "area": [[0, 3], [10, 3], [10, 6], [0, 6]] }, { "name": "Dock", "area": [[0, 0], [2, 0], [2, 2]] }] }"#);
        let replaced = with(&there, &areas, false);
        assert_eq!((replaced.keep_clear[0].up_to, replaced.keep_clear.len()), (Some(4.0), 2));
        let beside = with(&there, &areas, true);
        assert_eq!(beside.keep_clear.iter().map(|area| area.name.as_str()).collect::<Vec<_>>(), ["Aisle", "Aisle 2", "Dock"], "an area's name is its own");
        assert_eq!(beside.keep_clear[1].up_to, None);
    }

    #[test]
    fn what_a_layer_holds_is_said_in_few_words() {
        let pillars = holds(&json!({ "name": "P", "holds": { "block": 15, "fill (closed)": 15 }, "blocks": ["PILLAR (15)"], "sizes": ["0.5 x 0.5 (15)"] }));
        assert_eq!(pillars.short, "15 of 0.5 \u{d7} 0.5 m");
        assert_eq!(pillars.all, ["Holds 15 blocks, 15 fills.", "Closed shapes: 15 of 0.5 \u{d7} 0.5 m.", "Blocks: PILLAR (15)."]);
        let lines = holds(&json!({ "name": "W", "holds": { "arc": 1, "hatch (closed)": 2, "line": 24 } }));
        assert_eq!(lines.short, "24 lines, 2 hatches");
    }
}
