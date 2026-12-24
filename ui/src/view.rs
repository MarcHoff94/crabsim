//! The view state: from the model, a live session's outputs and wall time, it works out what
//! the window draws and which controls it offers. Bevy and egui only draw what it says.

use crate::camera::Camera;
use crate::flaws::{why_placeholder, Flaws};
pub use crabsim::time::{format_time, format_time_exact, parse_time};
use crate::marks::Marks;
pub use crate::marks::{Intervention, Mark};
use crabsim_catalogue::bottleneck::{likely_bottleneck, LikelyBottleneck, Shares};
use crabsim_model::{NoKind, State};
use crabsim::{
    ModelDescription, ObjectKind, ObjectStatistics, SessionOutput, Picture, ProcessState, RunState, SessionStatus,
    SimTime, Spread, Interruption, TimeMode, FillStatistics, Side};
use std::collections::VecDeque;
use std::time::Duration;

/// A point on the floor in metres, or on screen in pixels.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub min: Point,
    pub max: Point,
}

/// One material-flow object as the 2D view draws it: a rectangle on the floor, seen from above.
#[derive(Debug, Clone, PartialEq)]
pub struct ObjectView {
    pub id: u32,
    pub kind: ObjectKind,
    pub name: String,
    /// The instance's stream, which a model file keeps through every edit (ADR 0012), so it
    /// names the instance across renames, moves and the ids shifting when another is removed.
    pub stream: u64,
    pub centre: Point,
    /// Along the object's own x axis, before rotation.
    pub length: f64,
    pub width: f64,
    /// Counterclockwise, seen from above.
    pub rotation_degrees: f64,
    /// How high it stands, in metres, from its position.
    pub z: f64,
    /// A conveyor's path, which it is drawn along, and which places its MUs, its ends and where a
    /// click finds it. Nothing for any other object.
    pub shape: Option<Shape>,
    /// A cross conveyor's four sides, by `Side::index`: what each is for. Nothing for any other
    /// object.
    pub sides: Option<[SideUse; 4]>,
    /// An Indexing table's places (ADR 0034), drawn round it. Nothing for any other object.
    pub table: Option<TableLayout>,
}

/// An Indexing table's places as the view draws them: how many, and where it loads and unloads,
/// each counted from 0. Place 1 is at the left, the places following it clockwise, the way the
/// table turns.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TableLayout {
    pub places: u16,
    pub load: u16,
    pub unload: u16,
}

/// What a place of an Indexing table is for, as drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaceRole {
    Load,
    Unload,
    /// Loaded and unloaded at the same place.
    LoadAndUnload,
    Work,
}

/// What a cross conveyor's side is for (spec issue 148): nothing, MUs coming in from `from`, or
/// MUs leaving to `to`, with the destinations the side lists, which MUs going there turn to.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum SideUse {
    #[default]
    Free,
    Entry { from: u32 },
    Exit { to: u32, destinations: Vec<String> },
}

/// A conveyor's path as the view draws it (spec issue 141): points along its centreline, in the
/// order its MUs travel, relative to its centre so they move with it, and labels for its rises,
/// helices and heights.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Shape {
    pub width: f64,
    pub points: Vec<ShapePoint>,
    pub labels: Vec<(Point, String)>,
}

/// One point along a conveyor's centreline.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShapePoint {
    /// How far along it from where its MUs enter, in metres in 3D, as an MU's place on it is.
    pub along: f64,
    /// Relative to the conveyor's centre.
    pub at: Point,
    /// The way its MUs head there, counterclockwise from the x axis.
    pub heading_degrees: f64,
    pub z: f64,
}

impl Shape {
    /// A straight conveyor of `length` and `width`, turned by `rotation_degrees`, centred on its
    /// middle: what a conveyor is without a drawing of its path.
    pub fn straight(length: f64, width: f64, rotation_degrees: f64) -> Shape {
        let end = |x: f64, along: f64| ShapePoint { along, at: rotate(Point { x, y: 0.0 }, rotation_degrees), heading_degrees: rotation_degrees, z: 0.0 };
        Shape { width, points: vec![end(-length / 2.0, 0.0), end(length / 2.0, length)], labels: Vec::new() }
    }

    /// Its length, along it in 3D.
    pub fn length(&self) -> f64 {
        self.points.last().map_or(0.0, |point| point.along)
    }

    /// Where a place `along` it is, relative to its centre, and the way MUs head there, between
    /// the two points around it. Clamped to its ends.
    pub fn at(&self, along: f64) -> (Point, f64) {
        let Some(first) = self.points.first() else { return (Point::default(), 0.0) };
        let after = self.points.partition_point(|point| point.along < along);
        if after == 0 {
            return (first.at, first.heading_degrees);
        }
        let Some(&next) = self.points.get(after) else {
            let last = self.points[self.points.len() - 1];
            return (last.at, last.heading_degrees);
        };
        let previous = self.points[after - 1];
        let share = if next.along > previous.along { (along - previous.along) / (next.along - previous.along) } else { 0.0 };
        let at = Point { x: previous.at.x + (next.at.x - previous.at.x) * share, y: previous.at.y + (next.at.y - previous.at.y) * share };
        // Between two points the heading turns evenly, the short way round.
        let turn = (next.heading_degrees - previous.heading_degrees + 540.0).rem_euclid(360.0) - 180.0;
        (at, previous.heading_degrees + turn * share)
    }

    /// The band it covers, `half` metres to each side of its centreline, going round: along its
    /// left side, then back along its right, relative to its centre.
    pub fn band(&self, half: f64) -> Vec<Point> {
        let side = |point: &ShapePoint, sign: f64| {
            let (sin, cos) = point.heading_degrees.to_radians().sin_cos();
            Point { x: point.at.x - sin * half * sign, y: point.at.y + cos * half * sign }
        };
        let mut band: Vec<Point> = self.points.iter().map(|point| side(point, 1.0)).collect();
        band.extend(self.points.iter().rev().map(|point| side(point, -1.0)));
        band
    }
}

/// A connection drawn from the edge of one object to the edge of its successor, or from and to
/// the middle of a cross conveyor's side.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Connection {
    pub from: u32,
    pub to: u32,
    pub start: Point,
    pub end: Point,
    /// The side of `from` it leaves by, where `from` is a cross conveyor.
    pub from_side: Option<Side>,
    /// The side of `to` it comes in by, where `to` is a cross conveyor.
    pub to_side: Option<Side>,
}

/// About how long a dash of a placeholder's outline is, and the gap after it, in metres.
const DASH: f64 = 0.2;

/// What a mark of the problems of a model is on (spec issue 353, PR E3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MarkedOn {
    Object(u32),
    /// A connection, from and to.
    Connection(u32, u32),
}

/// The problems of one object or connection, marked on the canvas.
#[derive(Debug, Clone, PartialEq)]
pub struct ProblemMark {
    pub on: MarkedOn,
    /// What each says, in file order.
    pub messages: Vec<String>,
}

impl ProblemMark {
    /// What hovering over it says: its first problem, and how many more there are.
    pub fn hover(&self) -> String {
        let first = self.messages.first().map_or("", String::as_str);
        match self.messages.len() {
            0 | 1 => first.to_string(),
            2 => format!("{first}\nand 1 more problem"),
            several => format!("{first}\nand {} more problems", several - 1),
        }
    }
}

/// What an object's colour says.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Shade {
    /// No state has arrived yet.
    Unknown,
    Idle,
    Busy,
    /// A Buffer with MUs in it, none of which is kept from leaving.
    Holding,
    Blocked,
    /// A place taken for an MU a conveyor or a Station unloading is handing over.
    Receiving,
    /// A Station taking an MU in, for its load time (ADR 0034).
    Loading,
    /// A Station handing a finished MU over, for its unload time (ADR 0034).
    Unloading,
    Paused,
    Failed,
    Stopped,
}

/// The run controls in the top bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Control {
    Init,
    Start,
    Halt,
    Reset,
    StepBack,
    StepForward,
}

/// What pressing Step back should do. Stepping back goes to the instant before the one on
/// screen, and drops the interventions after it, so the window asks first when there are any.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepBack {
    /// Step back: it drops no intervention.
    Now,
    /// Stepping back goes to this instant and drops interventions after it, so confirm first,
    /// then go back to it.
    Confirm(SimTime),
    /// The view doesn't know where stepping back goes, and it might drop interventions. Halt if
    /// advancing, ask the session with `locate_step_back`, note it with `locating_step_back`, and
    /// take the answer from `located_step_back`.
    Locate,
}

/// Why a time typed in to jump to can't be gone to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JumpProblem {
    /// The model has problems, so nothing runs.
    HasProblems,
    /// There is no run to go back in until Init.
    NotInitialised,
    NotATime,
}

/// What going on to a later time should do. Animated, a trip far ahead can take hours at the
/// speed asked for, so the window asks first whether to race there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GoingOn {
    /// Go there.
    Now,
    /// Getting there animated would take about `wall` of wall time, more than `LONG_TRIP`, so ask
    /// whether to race there, with animation off for the trip, or animate anyway.
    Ask { wall: Duration },
}

/// The longest an animated trip to a later time takes before going there asks first.
pub const LONG_TRIP: Duration = Duration::from_secs(60);

/// A trip raced there after asking, with animation off until it ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Trip {
    /// Sent, but the session hasn't said it is advancing yet.
    Sent,
    Racing,
}

/// Why a time typed in as the end time can't be used.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EndTimeProblem {
    NotATime,
    /// An end time has to be later than shown time.
    NotLater,
}

/// How much simulation time passes per unit of wall time to start with: 60 times real time, which
/// shows the demo at about 30 events a second.
pub const DEFAULT_SPEED: f64 = 60.0;
/// How many of the code log's lines computed ahead of shown time the Log tab lists, greyed, after
/// those up to it: a few, so the lines at shown time stay in sight above them.
const LOG_AHEAD_LISTED: usize = 3;
pub const MIN_SPEED: f64 = 0.1;
/// A simulated year in about half a minute.
pub const MAX_SPEED: f64 = 1_000_000.0;

/// How far back the achieved speed is measured, in wall time.
const ACHIEVED_WINDOW: Duration = Duration::from_secs(2);
/// The least wall time measured before the achieved speed is shown.
const ACHIEVED_MINIMUM: Duration = Duration::from_secs(1);
/// Playback counts as falling behind below this share of the speed asked for.
const BEHIND: f64 = 0.95;

/// How tall names under objects are on the floor, in metres, so they shrink and grow with the
/// model as the view zooms.
const LABEL_METRES: f64 = 0.5;
/// Names smaller than this, in pixels, can't be read, so they aren't drawn.
pub const MIN_LABEL_PIXELS: f64 = 5.0;
/// Names grow no bigger than this when zoomed in close, the size of the panels' text.
pub const MAX_LABEL_PIXELS: f64 = 16.0;

/// How much of its place among several an MU may take, at most, so MUs side by side in an object
/// show apart.
const MU_FILL: f64 = 0.9;

/// How many MUs an object holds have their numbers in the object window, the rest counted.
pub const HOLDS_LISTED: usize = 50;
/// MUs are drawn from this zoom on, where the built-in MU, 0.4 m wide, is 3 pixels across.
pub const MU_MIN_PIXELS_PER_METRE: f64 = 7.5;
/// The fastest speed at which MUs are drawn while advancing. Faster, they jump about too quickly
/// to follow, so holders show a count instead.
pub const MU_MAX_SPEED: f64 = 120.0;

/// One MU as drawn, in the object that holds it: always a rectangle of its own footprint, its
/// length along the holder's, so it looks the same wherever it is (ADR 0021).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MuMarker {
    pub mu: u32,
    pub holder: u32,
    /// Its footprint's centre.
    pub at: Point,
    /// Drawn this long and wide: its footprint, or in an object without geometry holding several,
    /// the same shape shrunk to fit its place among them.
    pub length: f64,
    pub width: f64,
    pub rotation_degrees: f64,
    /// Its MU kind, which its MU class gives, for its colour (`theme::mu_colour`).
    pub kind: usize,
    /// How deep it is carried (ADR 0036): 0 for an MU in an object, 1 for one on such an MU's
    /// load, and so on, each drawn above its carrier, a layer above the one below it.
    pub depth: u32,
}

/// Which text the canvas shows, switched in turn by `i`. A conveyor's or a cross conveyor's name
/// is never shown: it would lie over its neighbours, such as the Spur's over the Fork.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Labels {
    /// The names.
    #[default]
    Names,
    /// The names and the annotations: a cross conveyor's exits and a conveyor's rises, helices
    /// and heights.
    All,
    /// No names or annotations at all, for the model's layout alone.
    None,
}

impl Labels {
    /// The next in turn: names, all, none, then names again.
    pub fn next(self) -> Labels {
        match self {
            Labels::Names => Labels::All,
            Labels::All => Labels::None,
            Labels::None => Labels::Names,
        }
    }

    /// Whether an object of this kind has its name shown.
    pub fn shows_name(self, kind: ObjectKind) -> bool {
        self != Labels::None && !matches!(kind, ObjectKind::Conveyor | ObjectKind::CrossConveyor)
    }

    pub fn shows_annotations(self) -> bool {
        self == Labels::All
    }

    /// What the canvas shows now, in words.
    pub fn describe(self) -> &'static str {
        match self {
            Labels::Names => "Names shown, annotations hidden",
            Labels::All => "Names and annotations shown: a cross conveyor's exits, a conveyor's rises and heights",
            Labels::None => "No names or annotations shown",
        }
    }
}

/// How long the window keeps drawing frames after something happens while halted, so that the
/// answer to a command reaches the screen. After that a halted window draws nothing.
const SETTLE: Duration = Duration::from_secs(1);

/// How long the window draws frames after it opens. On the owner's PC, with frames stopped after
/// 1 s, a thread started during startup kept a core busy until a burst of frames, such as from
/// moving the mouse, every time. With 3 s it still happened in 2 of 15 launches. The cause,
/// somewhere in Bevy or the graphics driver, wasn't found.
const STARTUP: Duration = Duration::from_secs(3);

/// The wait for a trip, as people say it: in minutes, hours or days.
pub fn wall_time_roughly(wall: Duration) -> String {
    let secs = wall.as_secs_f64();
    let (count, unit) = if secs < 3_600.0 {
        ((secs / 60.0).round().max(1.0), "minute")
    } else if secs < 2.0 * 86_400.0 {
        ((secs / 3_600.0).round(), "hour")
    } else {
        ((secs / 86_400.0).round(), "day")
    };
    let count = count as u64;
    format!("about {count} {unit}{}", if count == 1 { "" } else { "s" })
}

/// How far past an object's outgoing side its connect handle sits, in metres.
pub const HANDLE_GAP: f64 = 0.3;

/// Space between objects placed by the fallback, for objects the model hasn't placed.
const FALLBACK_SPACING: f64 = 3.0;

/// How long an object an agent changed stays lit, fading.
pub const LIT_FOR: Duration = Duration::from_millis(2500);

pub struct ViewState {
    /// How each conveyor's ends sit against its neighbours, by id (issue 242).
    end_fits: Vec<(u32, Vec<EndFit>)>,
    /// Objects an agent changed, each with when it stops being lit (spec issue 174, PR 2).
    lit: Vec<(u32, Duration)>,
    objects: Vec<ObjectView>,
    connections: Vec<Connection>,
    /// The model's kinds of MU, for an MU's size on a conveyor (ADR 0021).
    mu_kinds: Vec<crabsim::MuKind>,
    /// How each MU kind that carries arranges its places, x along, y across and z layers, by
    /// `MuKindId` (ADR 0036): empty in a model where nothing carries, so its MUs cost no look-up.
    carrier_places: Vec<Option<[u32; 3]>>,
    picture: Picture,
    /// User code's log lines, as the log window shows them.
    code_log: crabsim::code_log::CodeLog,
    /// The session's performance reports, for the Performance window.
    performance: crate::performance::PerformanceView,
    /// The breakpoint on user code the session halted at, until it goes on.
    break_hit: Option<crabsim::BreakHit>,
    status: SessionStatus,
    initialised: bool,
    error: Option<String>,
    /// Wall time until which frames are wanted, however the session stands.
    settle_until: Duration,
    speed: f64,
    time_mode: TimeMode,
    /// Whether advancing is animated. See `LiveSession::set_animation`.
    animate: bool,
    /// Wall time and shown time while advancing, oldest first, over the last `ACHIEVED_WINDOW`.
    pace: VecDeque<(Duration, SimTime)>,
    /// The objects selected, in the order they were. One alone is the object the inspector shows.
    selection: Vec<u32>,
    /// The connection selected, from and to, instead of an object.
    selected_connection: Option<(u32, u32)>,
    /// Whether the statistics window is open, which wants full states as a selection does.
    statistics_open: bool,
    /// Instances something other than the selection is watching, such as an object window, by id.
    watched: Vec<u32>,
    /// The last full state, for what only a full state says, such as statistics.
    details: Option<RunState>,
    /// Whether something since the last full state may have changed it at the same shown time.
    details_stale: bool,
    /// When the window last asked the session for a full state.
    last_request: Option<Duration>,
    marks: Marks,
    /// Whether the window asked the session where stepping back goes and awaits the answer.
    locating: bool,
    /// Where the session halts by itself, as last set.
    end_time: Option<SimTime>,
    /// The model file changed during a run, so Reset will use the new model.
    model_changed: bool,
    /// A trip raced there with animation off, which goes on again when it ends.
    trip: Option<Trip>,
    /// A raced trip ended, so the window turns animation on in the session too.
    trip_ended: bool,
    /// The model's longest mean time between failures or repair time, which measuring periods
    /// should be long against.
    longest_failure_time: Option<SimTime>,
    /// How many problems the model has: with any, it is drawn and edited but never run.
    problems: usize,
    /// Why the scenario chosen can't run, which stops it as a model's problems do.
    cannot_play: Option<String>,
    /// The objects and connections those are about.
    problem_marks: Vec<ProblemMark>,
    /// The objects whose class can't be worked out, drawn as an outline, and why.
    placeholders: Vec<(u32, NoKind)>,
}

/// What Delete removes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Deletion {
    Connection { from: String, to: String },
    /// An instance, and its connections with it, as (from, to).
    Instance { name: String, connections: Vec<(String, String)> },
    /// Several instances, in model order, and every connection to or from any of them.
    Instances { names: Vec<String>, connections: Vec<(String, String)> },
}

impl Deletion {
    /// Whether the window asks before removing: when an instance's connections go with it.
    pub fn asks_first(&self) -> bool {
        matches!(self, Deletion::Instance { connections, .. } | Deletion::Instances { connections, .. } if !connections.is_empty())
    }
}

/// How one end of a conveyor sits against a neighbour connected there, as the model works it
/// out (`crabsim_model::Model::end_fits`), which `validate_model` warns of too (issue 242).
pub use crabsim_model::EndFit;

/// How far `point` is from the segment from `start` to `end`.
fn distance_to_segment(point: Point, start: Point, end: Point) -> f64 {
    let (dx, dy) = (end.x - start.x, end.y - start.y);
    let length_squared = dx * dx + dy * dy;
    let along = if length_squared == 0.0 { 0.0 } else { (((point.x - start.x) * dx + (point.y - start.y) * dy) / length_squared).clamp(0.0, 1.0) };
    let (x, y) = (start.x + along * dx, start.y + along * dy);
    ((point.x - x).powi(2) + (point.y - y).powi(2)).sqrt()
}

/// What the inspector says about the selected object.
#[derive(Debug, Clone, PartialEq)]
pub struct Inspection {
    pub id: u32,
    pub kind: ObjectKind,
    pub name: String,
    /// Busy, Blocked, Idle or Stopped.
    pub state: &'static str,
    pub contents: Vec<u32>,
    /// What each of the first `HOLDS_LISTED` MUs it holds carries directly, in place order, for
    /// those carrying any (ADR 0036): empty in a model where nothing carries.
    pub loads: Vec<(u32, Vec<u32>)>,
    /// Time left on the work in progress, frozen while interrupted.
    pub remaining: Option<SimTime>,
    /// Why it's blocked: the MU it holds and what each successor is doing.
    pub blocked: Option<String>,
    /// Why it's interrupted: each active interruption and since when, most serious first.
    pub interrupted_by: Vec<String>,
    /// What only a full state says. `None` until the session has sent one.
    pub details: Option<Details>,
    /// The interventions on offer, and which are on. `None` where there are none.
    pub interventions: Option<Offered>,
    /// For a conveyor, how each of its ends sits against each neighbour connected there
    /// (`ViewState::end_fits`), each described such as "Start: meets Feed".
    pub ends: Vec<EndFit>,
}

/// What only a full state says about an object, as of `as_of`.
#[derive(Debug, Clone, PartialEq)]
pub struct Details {
    pub as_of: SimTime,
    pub process_time: Option<SimTime>,
    pub configured_process_time: Option<SimTime>,
    /// The names of the predecessors waiting for it, longest waiting first.
    pub waiting: Vec<String>,
    pub statistics: ObjectStatistics,
    /// When the statistics began: at Init, or when they were last cleared.
    pub statistics_since: SimTime,
    /// Whether it holds a limited number of MUs, so it can be full.
    pub limited: bool,
    /// How many MUs a Station works on at once.
    pub capacity: u64,
    /// A Buffer's or Conveyor's fewest MUs and fill histogram.
    pub fill: Option<FillStatistics>,
    /// How much of a Conveyor's length its MUs took and how long they took to cross it.
    pub belt: Option<crabsim::BeltStatistics>,
    /// Each failure profile that can fail, with its figures.
    pub failure_profiles: Vec<crabsim::report::FailureProfileState>,
    /// How many MUs a Station worked on for their plan's step or detour, and how many not.
    pub plan: Option<crabsim::PlanCounts>,
    /// A cross conveyor's switching time and MUs out by side.
    pub cross: Option<crabsim::CrossStatistics>,
}

/// The statistics row for the MUs that left a cross conveyor by `side`.
fn out_by(side: Side) -> &'static str {
    match side {
        Side::Front => "Out at the front",
        Side::Back => "Out at the back",
        Side::Left => "Out at the left",
        Side::Right => "Out at the right",
    }
}

/// A fill histogram's median as the inspector and the statistics window say it: one number while bars are 1 MU
/// wide, otherwise the bar it lies in, such as "4 to 7" or "315 or more".
pub fn median_text(fill: &FillStatistics) -> String {
    match fill.median() {
        None => "–".to_string(),
        Some((from, Some(to))) if to == from => from.to_string(),
        Some((from, Some(to))) => format!("{from} to {to}"),
        Some((from, None)) => format!("{from} or more"),
    }
}

/// One bar of a Buffer's fill histogram as drawn: the MUs it covers, as text, and its share of the
/// time measured.
#[derive(Debug, Clone, PartialEq)]
pub struct FillBar {
    pub mus: String,
    pub share: f64,
}

/// A fill histogram's bars from the first to the last with any time, each with its share.
pub fn fill_bars(fill: &FillStatistics) -> Vec<FillBar> {
    let histogram = &fill.histogram;
    let total = histogram.total().as_millis() as f64;
    let Some(last) = histogram.bars.iter().rposition(|time| time.as_millis() > 0) else { return Vec::new() };
    (0..=last)
        .map(|bar| {
            let mus = match histogram.range(bar) {
                (from, Some(to)) if to == from => from.to_string(),
                (from, Some(to)) => format!("{from} to {to}"),
                (from, None) => format!("{from} or more"),
            };
            FillBar { mus, share: histogram.bars[bar].as_millis() as f64 / total }
        })
        .collect()
}

impl Inspection {
    /// Each failure profile's figures, by name, once the object has more than one or one that
    /// isn't on simulation time: how often it failed, its share of the time measured, and the
    /// availability it achieved on its own time basis. Otherwise the object's own rows say it.
    pub fn failure_profile_rows(&self) -> Vec<(String, String)> {
        let Some(details) = self
            .details
            .as_ref()
            .filter(|details| details.failure_profiles.len() > 1 || details.failure_profiles.iter().any(|profile| profile.time_basis != crabsim::TimeBasis::Simulation))
        else {
            return Vec::new();
        };
        let measured = details.statistics.measured_time().as_millis();
        details
            .failure_profiles
            .iter()
            .map(|profile| {
                let share = if measured == 0 { "–".to_string() } else { format!("{:.1} %", profile.time_failed.as_millis() as f64 * 100.0 / measured as f64) };
                let failing = if profile.failing_since.is_some() { ", failing now" } else { "" };
                let basis = match profile.time_basis {
                    crabsim::TimeBasis::Simulation => "",
                    crabsim::TimeBasis::Working => " on working time",
                    crabsim::TimeBasis::Processing => " on processing time",
                };
                let available = profile.availability().map_or(String::new(), |availability| format!(", {:.1} % available{basis}", availability * 100.0));
                (profile.name.clone(), format!("{} failures, {share} failed{available}{failing}", profile.failures))
            })
            .collect()
    }

    /// The object's statistics as the inspector's rows, only those that can vary for its type: a
    /// Source only makes MUs and waits to pass them on, and a Drain only takes them in, so their
    /// shares of time would always read 0% or 100%. None until a full state has arrived.
    pub fn statistics_rows(&self) -> Vec<(&'static str, String)> {
        let Some(details) = &self.details else { return Vec::new() };
        let statistics = &details.statistics;
        let measured = statistics.measured_time();
        let share = |time: SimTime| match measured.as_millis() {
            0 => "–".to_string(),
            total => format!("{:.1} %", time.as_millis() as f64 * 100.0 / total as f64),
        };
        let lead_time = statistics.lead_time_mean().map(|mean| ("Mean lead time", format_time_exact(mean)));
        // Every object can be interrupted, but a Source, Buffer or Drain seldom is, so its
        // interruptions show only once there have been some.
        let interrupted = statistics.failures > 0 || statistics.pauses > 0;
        let mut interruption_rows = vec![
            ("Failed", share(statistics.time_failed)),
            ("Paused", share(statistics.time_paused)),
            ("Failures", statistics.failures.to_string()),
            ("Pauses", statistics.pauses.to_string()),
        ];
        if let Some(availability) = statistics.achieved_availability() {
            interruption_rows.push(("Availability", format!("{:.1} %", availability * 100.0)));
        }
        let unless_never = |rows: Vec<(&'static str, String)>| if interrupted { rows } else { Vec::new() };
        // Only an object a conveyor hands MUs to is ever receiving.
        let receiving: Vec<(&'static str, String)> =
            if statistics.time_receiving > SimTime::ZERO { vec![("Receiving", share(statistics.time_receiving))] } else { Vec::new() };
        match self.kind {
            ObjectKind::Source => {
                let mut rows = vec![("MUs out", statistics.mus_out.to_string()), ("Blocked", share(statistics.time_blocked))];
                rows.extend(unless_never(interruption_rows));
                rows
            }
            ObjectKind::Drain => {
                let throughput = statistics.mus_per_hour().map_or_else(|| "–".to_string(), |per_hour| format!("{per_hour:.1} an hour"));
                let mut rows: Vec<_> = [("MUs in", statistics.mus_in.to_string()), ("Throughput", throughput)].into_iter().chain(lead_time).collect();
                rows.extend(receiving);
                rows.extend(unless_never(interruption_rows));
                rows
            }
            // Busy splits into three parts that add up to it, as a Station's with capacity, and
            // it shows how full it was, as a Buffer does, and how long MUs took to cross it.
            ObjectKind::Conveyor => {
                let mut rows = vec![
                    ("MUs in", statistics.mus_in.to_string()),
                    ("MUs out", statistics.mus_out.to_string()),
                    ("Busy", share(statistics.time_busy)),
                    ("  start taken", share(statistics.time_busy_full())),
                    ("  room at its start", share(statistics.time_busy_not_full)),
                    ("  partly blocked", share(statistics.time_busy_partly_blocked)),
                    ("Blocked", share(statistics.time_blocked)),
                    ("Empty", share(statistics.time_idle)),
                    ("Most MUs", statistics.max_contents.to_string()),
                ];
                if let Some(mean) = statistics.average_contents() {
                    rows.push(("Mean MUs", format!("{mean:.1}")));
                }
                if let Some(fill) = &details.fill {
                    rows.push(("Median MUs", median_text(fill)));
                }
                if let Some(belt) = &details.belt {
                    let taken = belt.mean_share_taken(measured).map_or_else(|| "–".to_string(), |taken| format!("{:.1} %", taken * 100.0));
                    rows.push(("Length taken", taken));
                    rows.push(("Most length taken", format!("{:.1} %", belt.max_share_taken() * 100.0)));
                    rows.push(("Mean crossing", belt.crossing_mean().map_or_else(|| "–".to_string(), format_time_exact)));
                    rows.push(("Longest crossing", format_time_exact(belt.crossing_max)));
                }
                rows.extend(unless_never(interruption_rows));
                rows
            }
            // One MU at a time: busy is all full, switching and releasing part of it.
            ObjectKind::CrossConveyor => {
                let mut rows = vec![("MUs in", statistics.mus_in.to_string()), ("MUs out", statistics.mus_out.to_string()), ("Busy", share(statistics.time_busy))];
                if let Some(cross) = &details.cross {
                    rows.push(("  switching", share(cross.time_switching)));
                }
                rows.extend([("Blocked", share(statistics.time_blocked)), ("Idle", share(statistics.time_idle))]);
                // How many left by each side, for the sides any left by.
                if let Some(cross) = &details.cross {
                    for side in Side::ALL {
                        let out = cross.mus_out[side.index()];
                        if out > 0 {
                            rows.push((out_by(side), out.to_string()));
                        }
                    }
                }
                if let Some(belt) = &details.belt {
                    rows.push(("Mean crossing", belt.crossing_mean().map_or_else(|| "–".to_string(), format_time_exact)));
                }
                rows.extend(unless_never(interruption_rows));
                rows
            }
            // A Buffer does no work, so it shows how full it was instead.
            ObjectKind::Buffer => {
                let mut rows = vec![
                    ("MUs in", statistics.mus_in.to_string()),
                    ("MUs out", statistics.mus_out.to_string()),
                    ("Holding", share(statistics.time_busy)),
                    ("Blocked", share(statistics.time_blocked)),
                    ("Empty", share(statistics.time_idle)),
                    ("Most MUs", statistics.max_contents.to_string()),
                ];
                if let Some(fill) = &details.fill {
                    rows.push(("Fewest MUs", fill.lowest.to_string()));
                }
                if let Some(mean) = statistics.average_contents() {
                    rows.push(("Mean MUs", format!("{mean:.1}")));
                }
                if let Some(fill) = &details.fill {
                    rows.push(("Median MUs", median_text(fill)));
                }
                if details.limited {
                    rows.push(("Full", share(statistics.time_full)));
                }
                rows.extend(receiving);
                rows.extend(unless_never(interruption_rows));
                rows
            }
            ObjectKind::Station => {
                let mut rows = vec![
                    ("MUs in", statistics.mus_in.to_string()),
                    ("MUs out", statistics.mus_out.to_string()),
                    ("Busy", share(statistics.time_busy)),
                ];
                // With capacity, busy splits into three parts that add up to it.
                if details.capacity > 1 {
                    rows.extend([
                        ("  every place in work", share(statistics.time_busy_full())),
                        ("  with free places", share(statistics.time_busy_not_full)),
                        ("  partly blocked", share(statistics.time_busy_partly_blocked)),
                    ]);
                }
                // Only a Station with a load or unload time ever loads or unloads (ADR 0034).
                if statistics.time_loading > SimTime::ZERO {
                    rows.push(("Loading", share(statistics.time_loading)));
                }
                if statistics.time_unloading > SimTime::ZERO {
                    rows.push(("Unloading", share(statistics.time_unloading)));
                }
                rows.extend([("Blocked", share(statistics.time_blocked)), ("Idle", share(statistics.time_idle))]);
                rows.extend(receiving);
                // Only a Station that worked on MUs with somewhere to go counts them.
                if let Some(plan) = details.plan.filter(|plan| plan.on_plan + plan.off_plan > 0) {
                    rows.extend([("On plan", plan.on_plan.to_string()), ("Off plan", plan.off_plan.to_string())]);
                }
                rows.extend(interruption_rows);
                rows
            }
        }
    }
}

impl Inspection {
    /// The three figures the docked panel's summary shows, by type: a Station's Busy, Blocked and
    /// Idle, with Busy full instead of Busy when it has a capacity above 1; a Buffer's mean and
    /// most MUs and its Full, or Empty with no limit; a Source's MUs out and Blocked; a Drain's
    /// MUs in, throughput and lead time. Empty until a full state has arrived.
    pub fn key_figures(&self) -> Vec<(&'static str, String)> {
        let rows = self.statistics_rows();
        let find = |label: &str| rows.iter().find(|(name, _)| *name == label).map(|(_, value)| value.clone());
        let pick = |wanted: &[(&'static str, &str)]| -> Vec<(&'static str, String)> {
            wanted.iter().filter_map(|&(shown, label)| find(label).map(|value| (shown, value))).collect()
        };
        let Some(details) = &self.details else { return Vec::new() };
        match self.kind {
            ObjectKind::Station if details.capacity > 1 => {
                pick(&[("Busy, full", "  every place in work"), ("Blocked", "Blocked"), ("Idle", "Idle")])
            }
            ObjectKind::Station => pick(&[("Busy", "Busy"), ("Blocked", "Blocked"), ("Idle", "Idle")]),
            ObjectKind::Buffer if details.limited => pick(&[("Mean MUs", "Mean MUs"), ("Most MUs", "Most MUs"), ("Full", "Full")]),
            ObjectKind::Buffer => pick(&[("Mean MUs", "Mean MUs"), ("Most MUs", "Most MUs"), ("Empty", "Empty")]),
            ObjectKind::Source => pick(&[("MUs out", "MUs out"), ("Blocked", "Blocked")]),
            ObjectKind::Drain => pick(&[("Throughput", "Throughput"), ("Lead time", "Mean lead time")]),
            ObjectKind::Conveyor => pick(&[("Busy, full", "  start taken"), ("Blocked", "Blocked"), ("Crossing", "Mean crossing")]),
            ObjectKind::CrossConveyor => pick(&[("Busy", "Busy"), ("Blocked", "Blocked"), ("Crossing", "Mean crossing")]),
        }
    }
}

impl Details {
    /// The process time in force, with the configured one beside it only when they differ, such as
    /// "00:00:20 (configured 00:00:10)". `None` for an object without one.
    pub fn process_time_text(&self) -> Option<String> {
        let now = self.process_time?;
        Some(match self.configured_process_time {
            Some(configured) if configured != now => format!("{} (configured {})", format_time_exact(now), format_time_exact(configured)),
            _ => format_time_exact(now),
        })
    }
}

/// A value an intervention changed during the run, which Reset either keeps, by saving it to the
/// model file, or drops.
#[derive(Debug, Clone, PartialEq)]
pub struct Change {
    pub object: u32,
    /// The instance's name, as the model file has it.
    pub name: String,
    /// The attribute, as a model file names it, such as `process_time`.
    pub attribute: &'static str,
    pub value: SimTime,
}

impl Change {
    /// Such as "Station 2's process time, 00:00:20".
    pub fn describe(&self) -> String {
        let attribute = match self.attribute {
            "process_time" => "process time",
            other => other,
        };
        format!("{}'s {attribute}, {}", self.name, format_time_exact(self.value))
    }
}

/// A Drain's line in the statistics window.
#[derive(Debug, Clone, PartialEq)]
pub struct DrainResult {
    pub id: u32,
    pub name: String,
    pub mus_in: u64,
    pub throughput_per_hour: Option<f64>,
    pub mean_lead_time: Option<SimTime>,
    /// MUs an hour, from the spread between measuring periods, once `MIN_PERIODS` are complete.
    pub throughput_interval: Option<Interval>,
}

/// A Buffer's line in the statistics window: how full it was.
#[derive(Debug, Clone, PartialEq)]
pub struct BufferResult {
    pub id: u32,
    pub name: String,
    pub mean: Option<f64>,
    pub median: String,
    pub most: u64,
    /// Its full share, from 0 to 1, when it has a limit.
    pub full: Option<f64>,
}

/// A Station's line in the statistics window: its shares of the time measured, from 0 to 1.
#[derive(Debug, Clone, PartialEq)]
pub struct StationResult {
    pub id: u32,
    pub name: String,
    pub busy: f64,
    /// Busy with every place in work: all of `busy` with capacity 1.
    pub busy_full: f64,
    pub blocked: f64,
    pub idle: f64,
    pub failed: f64,
    pub paused: f64,
    /// Receiving an MU a conveyor hands over, with nothing else going on.
    pub receiving: f64,
    /// Loading and unloading MUs, for its load and unload times (ADR 0034).
    pub loading: f64,
    pub unloading: f64,
    /// MUs it worked on for their plan's step or detour, and MUs it didn't (spec issue 148).
    pub on_plan: u64,
    pub off_plan: u64,
    /// From the spread between measuring periods, once `MIN_PERIODS` are complete.
    pub intervals: Option<StationIntervals>,
}

/// A cross conveyor's line in the statistics window: its shares of the time measured, from 0 to
/// 1, and how many MUs left by each side.
#[derive(Debug, Clone, PartialEq)]
pub struct CrossResult {
    pub id: u32,
    pub name: String,
    /// Busy, all of it full, as it holds one MU at a time.
    pub busy: f64,
    /// Switching or releasing, part of busy.
    pub switching: f64,
    pub blocked: f64,
    pub idle: f64,
    /// Failed or paused.
    pub interrupted: f64,
    /// By `Side::index`.
    pub mus_out: [u64; 4],
    /// From the spread between measuring periods, once `MIN_PERIODS` are complete.
    pub intervals: Option<StationIntervals>,
}

/// A Conveyor's line in the statistics window: its shares of the time measured, from 0 to 1, how
/// full it was and how long MUs took to cross it.
#[derive(Debug, Clone, PartialEq)]
pub struct ConveyorResult {
    pub id: u32,
    pub name: String,
    pub busy: f64,
    /// Busy with its start taken, so that no MU could enter: what the likely-bottleneck rule counts.
    pub busy_full: f64,
    pub blocked: f64,
    pub idle: f64,
    /// Failed or paused.
    pub interrupted: f64,
    pub mean_mus: Option<f64>,
    pub most: u64,
    /// The mean share of its length its MUs took.
    pub length_taken: Option<f64>,
    pub mean_crossing: Option<SimTime>,
    pub longest_crossing: SimTime,
    /// From the spread between measuring periods, once `MIN_PERIODS` are complete.
    pub intervals: Option<StationIntervals>,
}

/// A figure's 95% confidence interval from the spread between measuring periods, each period one
/// sample: `mean` plus or minus `half_width`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Interval {
    pub mean: f64,
    pub half_width: f64,
}

impl Interval {
    fn of(spread: Spread) -> Option<Interval> {
        Some(Interval { mean: spread.mean()?, half_width: spread.half_width()? })
    }

    pub fn low(&self) -> f64 {
        self.mean - self.half_width
    }

    pub fn high(&self) -> f64 {
        self.mean + self.half_width
    }

    /// Whether the two can't be told apart: their intervals share a value.
    pub fn overlaps(&self, other: &Interval) -> bool {
        self.low() <= other.high() && other.low() <= self.high()
    }
}

/// A Station's shares of time as intervals, as the statistics window's columns have them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StationIntervals {
    pub busy: Interval,
    pub busy_full: Interval,
    pub blocked: Interval,
    pub idle: Interval,
    /// Failed or paused.
    pub interrupted: Interval,
    /// Busy and full or interrupted, which the likely-bottleneck rule ranks by.
    pub full_or_interrupted: Interval,
}

/// How far measuring periods have got.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PeriodsSoFar {
    pub length: SimTime,
    pub complete: u64,
}

/// How many measuring periods have to be complete before the statistics window gives intervals. Fewer
/// give intervals too wide to say much, and too few samples to trust their spread.
pub const MIN_PERIODS: u64 = 5;

/// A measuring period should be at least this many times the model's longest mean time between
/// failures or mean repair time, or periods follow each other too closely to be independent
/// samples, and intervals come out too narrow.
pub const PERIOD_FAILURE_FACTOR: u64 = 5;

/// The measuring period runs use until the user sets another: an hour of simulated time.
pub const DEFAULT_MEASURING_PERIOD: SimTime = SimTime::from_secs(3_600);

/// What the statistics window shows, from the run's full state at `as_of`.
#[derive(Debug, Clone, PartialEq)]
pub struct Results {
    pub as_of: SimTime,
    /// When the statistics began: at Init, or when they were last cleared.
    pub since: SimTime,
    pub drains: Vec<DrainResult>,
    /// In model order.
    pub stations: Vec<StationResult>,
    /// Some Station has a capacity above 1, so its full share differs from its busy share.
    pub with_capacity: bool,
    /// Some Station has been receiving, so the Stations' table has a column for it.
    pub with_receiving: bool,
    /// Some Station has loaded or unloaded MUs, so the Stations' table has columns for them.
    pub with_handling: bool,
    /// Some Station worked on MUs with somewhere to go, so the Stations' table counts them on and
    /// off plan.
    pub with_plans: bool,
    /// In model order.
    pub buffers: Vec<BufferResult>,
    /// In model order.
    pub conveyors: Vec<ConveyorResult>,
    /// In model order.
    pub crosses: Vec<CrossResult>,
    /// By the catalogue's rule, the same `find_bottleneck` gives agents.
    pub bottleneck: Option<LikelyBottleneck>,
    /// How far measuring periods have got, when the run measures in them.
    pub periods: Option<PeriodsSoFar>,
    /// The runner-up the likely bottleneck can't be told from: their full-or-interrupted intervals
    /// overlap. Only once intervals are given.
    pub too_close: Option<String>,
    /// The model's longest mean time between failures or repair time, when the measuring period
    /// is shorter than `PERIOD_FAILURE_FACTOR` times it.
    pub short_against: Option<SimTime>,
    /// crabsim's own notes on the run at shown time, never verdicts (ADR 0030, spec issue 253):
    /// gridlocks, cycles of objects stuck for good.
    pub gridlocks: Vec<GridlockResult>,
}

/// A gridlock as the statistics window shows it: the objects in the cycle, each waiting for the
/// next and the last for the first, with the MUs they hold.
#[derive(Debug, Clone, PartialEq)]
pub struct GridlockResult {
    /// Each object's id and name, in the order of waiting.
    pub objects: Vec<(u32, String)>,
    pub mus: Vec<u32>,
}

/// The interventions a Station offers, and which are on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Offered {
    pub paused: bool,
    pub stopped: bool,
}

/// How often, in wall time, a full state is asked for while one is wanted.
const DETAILS_INTERVAL: Duration = Duration::from_millis(500);

impl ViewState {
    /// A view of `model`, before any output. An object the model hasn't named is called by
    /// its type and id, and one it hasn't placed stands in a row below the origin.
    pub fn new(model: &ModelDescription) -> ViewState {
        let mut objects: Vec<ObjectView> = (0..model.object_count())
            .map(|id| {
                let kind = model.kind(id);
                let size = model.dimensions(id);
                let centre = match model.position(id) {
                    Some(position) => Point { x: position.x, y: position.y },
                    None => Point { x: id as f64 * FALLBACK_SPACING, y: -FALLBACK_SPACING },
                };
                ObjectView {
                    id,
                    kind,
                    name: model.name(id).map_or_else(|| format!("{kind:?} {id}"), str::to_owned),
                    stream: model.stream(id),
                    centre,
                    length: size.length,
                    width: size.width,
                    rotation_degrees: size.rotation_degrees,
                    z: model.position(id).map_or(0.0, |position| position.z),
                    shape: (kind == ObjectKind::Conveyor).then(|| Shape::straight(size.length, size.width, size.rotation_degrees)),
                    sides: (kind == ObjectKind::CrossConveyor).then(Default::default),
                    table: model.indexing(id).map(|indexing| TableLayout { places: indexing.times.len() as u16, load: indexing.load, unload: indexing.unload }),
                }
            })
            .collect();
        let mut connections: Vec<Connection> = (0..model.object_count())
            .flat_map(|from| model.successors(from).iter().map(move |&to| (from, to)))
            .map(|(from, to)| {
                let (from_side, to_side) = model.connection_sides(from, to);
                Connection { from, to, start: Point::default(), end: Point::default(), from_side, to_side }
            })
            .collect();
        for connection in &connections {
            if let Some(side) = connection.from_side {
                objects[connection.from as usize].set_side(side, SideUse::Exit { to: connection.to, destinations: Vec::new() });
            }
            if let Some(side) = connection.to_side {
                objects[connection.to as usize].set_side(side, SideUse::Entry { from: connection.from });
            }
        }
        place_connections(&objects, &mut connections);
        ViewState {
            end_fits: Vec::new(),
            objects,
            connections,
            mu_kinds: model.mu_kinds().to_vec(),
            carrier_places: {
                let places: Vec<_> = (0..model.mu_kinds().len()).map(|kind| model.carrier_places(kind as crabsim::MuKindId)).collect();
                if places.iter().any(Option::is_some) { places } else { Vec::new() }
            },
            picture: Picture::new(),
            code_log: Default::default(),
            performance: Default::default(),
            break_hit: None,
            status: SessionStatus::Halted,
            initialised: false,
            error: None,
            settle_until: STARTUP,
            lit: Vec::new(),
            speed: DEFAULT_SPEED,
            time_mode: TimeMode::Continuous,
            pace: VecDeque::new(),
            selection: Vec::new(),
            selected_connection: None,
            details: None,
            details_stale: false,
            last_request: None,
            marks: Marks::default(),
            locating: false,
            end_time: None,
            model_changed: false,
            trip: None,
            trip_ended: false,
            longest_failure_time: model.longest_failure_time(),
            problems: 0,
            cannot_play: None,
            problem_marks: Vec::new(),
            placeholders: Vec::new(),
            animate: true,
            statistics_open: false,
            watched: Vec::new(),
        }
    }

    /// Notes what is wrong with the model drawn (ADR 0041): nothing runs, its connections are
    /// those of the file, also one a run can't have, and what each problem is about is marked.
    pub fn set_flaws(&mut self, flaws: &Flaws) {
        self.problems = flaws.issues.len();
        self.placeholders = flaws.placeholders.iter().map(|placeholder| (placeholder.id, placeholder.why.clone())).collect();
        self.connections.clear();
        for object in &mut self.objects {
            object.sides = object.sides.as_ref().map(|_| Default::default());
        }
        let count = self.objects.len() as u32;
        for found in flaws.connections.iter().filter(|found| found.from < count && found.to < count && found.from != found.to) {
            // Two between the same objects lie on one line.
            if self.connections.iter().any(|known| (known.from, known.to) == (found.from, found.to)) {
                continue;
            }
            if let Some(side) = found.from_side {
                self.objects[found.from as usize].set_side(side, SideUse::Exit { to: found.to, destinations: Vec::new() });
            }
            if let Some(side) = found.to_side {
                self.objects[found.to as usize].set_side(side, SideUse::Entry { from: found.from });
            }
            self.connections.push(Connection { from: found.from, to: found.to, start: Point::default(), end: Point::default(), from_side: found.from_side, to_side: found.to_side });
        }
        place_connections(&self.objects, &mut self.connections);
        self.problem_marks.clear();
        for issue in &flaws.issues {
            let on = match (issue.connection, issue.instance) {
                (Some((from, to)), _) => MarkedOn::Connection(from, to),
                (None, Some(id)) => MarkedOn::Object(id),
                (None, None) => continue,
            };
            match self.problem_marks.iter_mut().find(|mark| mark.on == on) {
                Some(mark) => mark.messages.push(issue.message.clone()),
                None => self.problem_marks.push(ProblemMark { on, messages: vec![issue.message.clone()] }),
            }
        }
    }

    /// How many problems the model drawn has: none for one that can run.
    pub fn problems(&self) -> usize {
        self.problems
    }

    /// Each object and connection a problem is about, with where its mark stands: at the top left
    /// of an object, opposite its verdict badge, and in the middle of a connection's line.
    pub fn problem_marks(&self) -> Vec<(Point, &ProblemMark)> {
        self.problem_marks
            .iter()
            .filter_map(|mark| {
                let at = match mark.on {
                    MarkedOn::Object(id) => self.objects.get(id as usize)?.top_left(),
                    MarkedOn::Connection(from, to) => {
                        let line = self.connections.iter().find(|line| (line.from, line.to) == (from, to))?;
                        Point { x: (line.start.x + line.end.x) / 2.0, y: (line.start.y + line.end.y) / 2.0 }
                    }
                };
                Some((at, mark))
            })
            .collect()
    }

    /// The problems of one object, if it has any.
    pub fn problem_mark_of(&self, id: u32) -> Option<&ProblemMark> {
        self.problem_marks.iter().find(|mark| mark.on == MarkedOn::Object(id))
    }

    /// The objects whose class can't be worked out, each with why.
    pub fn placeholders(&self) -> &[(u32, NoKind)] {
        &self.placeholders
    }

    /// Why the class of this object can't be worked out, for one drawn as a placeholder.
    pub fn placeholder(&self, id: u32) -> Option<&NoKind> {
        self.placeholders.iter().find(|(placeholder, _)| *placeholder == id).map(|(_, why)| why)
    }

    /// Why nothing runs, such as "Fix the model's 3 problems to run it", for a model with
    /// problems, or a scenario chosen that can't run.
    pub fn fix_first(&self) -> Option<String> {
        if self.problems > 0 {
            return Some(crate::flaws::fix_first(self.problems, "run"));
        }
        self.cannot_play.clone()
    }

    /// Says why the scenario chosen can't run (`Workspace::cannot_play`), if it can't.
    pub fn set_cannot_play(&mut self, why: Option<String>) {
        self.cannot_play = why;
    }

    /// The last full state of the run, after Init, which `results` is worked out from.
    pub fn full_state(&self) -> Option<&RunState> {
        self.details.as_ref().filter(|state| state.initialised)
    }

    /// How each end of the conveyor `id` sits against each neighbour connected there, its
    /// predecessors at its start and its successors at its end, as `set_end_fits` gave them.
    /// Empty for anything else.
    pub fn end_fits(&self, id: u32) -> Vec<EndFit> {
        self.end_fits.iter().find(|(of, _)| *of == id).map(|(_, fits)| fits.clone()).unwrap_or_default()
    }

    /// How each conveyor's ends sit against its neighbours, by id, as the model file places them
    /// (`Workspace::end_fits`), for its object window.
    pub fn set_end_fits(&mut self, fits: Vec<(u32, Vec<EndFit>)>) {
        self.end_fits = fits;
    }

    /// Draws each conveyor named along its path, as the model file lays it, rather than straight
    /// along its rotation, and its connections from and to its ends.
    pub fn set_shapes(&mut self, shapes: Vec<(u32, Shape)>) {
        for (id, shape) in shapes {
            if let Some(object) = self.objects.get_mut(id as usize).filter(|object| object.kind == ObjectKind::Conveyor) {
                object.shape = Some(shape);
            }
        }
        place_connections(&self.objects, &mut self.connections);
    }

    /// Labels each cross conveyor's exit sides with the destinations they list, as the model file
    /// names them: for each cross conveyor by id, each side's names.
    pub fn set_exit_lists(&mut self, lists: Vec<(u32, Vec<(Side, Vec<String>)>)>) {
        for (id, sides) in lists {
            let Some(uses) = self.objects.get_mut(id as usize).and_then(|object| object.sides.as_mut()) else { continue };
            for (side, names) in sides {
                if let SideUse::Exit { destinations, .. } = &mut uses[side.index()] {
                    *destinations = names;
                }
            }
        }
    }

    /// Of the cross conveyor `id`'s free sides, the one whose middle is nearest `floor`, which a
    /// connection dragged to or from it is made at. `None` for any other object, or when every
    /// side has a connection.
    pub fn free_side_near(&self, id: u32, floor: Point) -> Option<Side> {
        let object = self.objects.get(id as usize)?;
        let sides = object.sides.as_ref()?;
        Side::ALL
            .into_iter()
            .filter(|side| sides[side.index()] == SideUse::Free)
            .map(|side| (distance(object.side_middle(side), floor), side))
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, side)| side)
    }

    /// The arrows drawn on each cross conveyor: at each entry side one pointing in, and at each
    /// exit side one pointing out, from and to the side's middle, inside its footprint.
    pub fn side_arrows(&self) -> Vec<(Point, Point)> {
        let mut arrows = Vec::new();
        for object in &self.objects {
            let Some(sides) = &object.sides else { continue };
            let reach = 0.3 * object.length.min(object.width);
            for side in Side::ALL {
                let edge = object.side_middle(side);
                let inside = object.local_to_world(scaled(side_local(side, object.length, object.width), 1.0 - 2.0 * reach / object.across(side)));
                match sides[side.index()] {
                    SideUse::Entry { .. } => arrows.push((edge, inside)),
                    SideUse::Exit { .. } => arrows.push((inside, edge)),
                    SideUse::Free => {}
                }
            }
        }
        arrows
    }

    /// Each Indexing table's ring: its centre and radius, on the floor.
    pub fn table_rings(&self) -> Vec<(Point, f64)> {
        self.objects.iter().filter(|object| object.table.is_some()).map(|object| (object.centre, object.table_radius())).collect()
    }

    /// Each place of every Indexing table: where it is, how big it is drawn and what it is for.
    pub fn table_places(&self) -> Vec<(Point, f64, PlaceRole)> {
        let mut places = Vec::new();
        for object in &self.objects {
            let Some(table) = object.table else { continue };
            let size = object.place_radius(table.places);
            for place in 0..table.places {
                let role = match (place == table.load, place == table.unload) {
                    (true, true) => PlaceRole::LoadAndUnload,
                    (true, false) => PlaceRole::Load,
                    (false, true) => PlaceRole::Unload,
                    (false, false) => PlaceRole::Work,
                };
                places.push((object.place_spot(place, table.places), size, role));
            }
        }
        places
    }

    /// The straight ways across each cross conveyor: from each entry side's middle to the
    /// opposite side's, where that side is an exit, the way MUs no exit lists go.
    pub fn straight_ways(&self) -> Vec<(Point, Point)> {
        let mut ways = Vec::new();
        for object in &self.objects {
            let Some(sides) = &object.sides else { continue };
            for side in Side::ALL {
                if matches!(sides[side.index()], SideUse::Entry { .. }) && matches!(sides[side.opposite().index()], SideUse::Exit { .. }) {
                    ways.push((object.side_middle(side), object.side_middle(side.opposite())));
                }
            }
        }
        ways
    }

    /// Each cross conveyor's exit sides that list destinations, labelled with them just outside
    /// the side, such as "Mill, Rework".
    pub fn exit_labels(&self) -> Vec<(Point, String)> {
        let mut labels = Vec::new();
        for object in &self.objects {
            let Some(sides) = &object.sides else { continue };
            for side in Side::ALL {
                if let SideUse::Exit { destinations, .. } = &sides[side.index()]
                    && !destinations.is_empty()
                {
                    let (sin, cos) = (object.rotation_degrees + side_heading(side)).to_radians().sin_cos();
                    let edge = object.side_middle(side);
                    labels.push((Point { x: edge.x + cos * EXIT_LABEL_GAP, y: edge.y + sin * EXIT_LABEL_GAP }, destinations.join(", ")));
                }
            }
        }
        labels
    }

    /// A view of `model` that keeps the window's settings from `old`: its speed, time mode, end
    /// time and animation, which the window gives the new session too.
    pub fn with_settings_of(model: &ModelDescription, old: &ViewState) -> ViewState {
        let mut view = ViewState::new(model);
        view.speed = old.speed;
        view.time_mode = old.time_mode;
        view.end_time = old.end_time;
        // A raced trip is over for a new session, so animation is as it was before it.
        view.animate = old.animate || old.trip.is_some();
        view
    }

    /// Whether advancing is animated.
    pub fn animate(&self) -> bool {
        self.animate
    }

    /// Notes that animation went on or off, as the window tells the session too.
    pub fn set_animate(&mut self, on: bool) {
        self.animate = on;
        // The user chose, so a raced trip leaves animation as they set it.
        self.trip = None;
        self.pace.clear();
    }

    /// What going on to `to` should do: ask first when animated it would take more than
    /// `LONG_TRIP` of wall time at the speed asked for, up to the end time if that comes first.
    /// Skipping gaps can make a trip shorter, which this doesn't foresee. Going back never asks
    /// this.
    pub fn going_on(&self, to: SimTime) -> GoingOn {
        let shown = self.picture.shown();
        let to = self.end_time.map_or(to, |end| to.min(end));
        if !self.animate || to <= shown {
            return GoingOn::Now;
        }
        let wall = Duration::from_millis((to.saturating_sub(shown).as_millis() as f64 / self.speed).round() as u64);
        if wall > LONG_TRIP { GoingOn::Ask { wall } } else { GoingOn::Now }
    }

    /// Notes that the user chose to race to a later time: the window turns animation off and
    /// goes there. Animation goes on again when the trip ends, by arriving, Halt or anything else
    /// that stops the run, and `trip_ended` then tells the window to say so to the session.
    pub fn race_to(&mut self) {
        self.animate = false;
        self.pace.clear();
        self.trip = Some(if self.status == SessionStatus::Advancing { Trip::Racing } else { Trip::Sent });
        self.trip_ended = false;
    }

    /// Whether a raced trip has just ended, so the window turns animation on in the session.
    /// True once per trip.
    pub fn trip_ended(&mut self) -> bool {
        std::mem::take(&mut self.trip_ended)
    }

    fn end_trip(&mut self) {
        self.trip = None;
        self.animate = true;
        self.trip_ended = true;
    }

    /// Takes in one output from the session, read at wall time `wall`.
    pub fn observe(&mut self, output: &SessionOutput, wall: Duration) {
        let shown_before = self.picture.shown();
        self.picture.observe(output);
        self.code_log.observe(output);
        match output {
            SessionOutput::State(state) => {
                self.initialised = state.initialised;
                // Gone back, on or Reset: no longer at the breakpoint.
                if self.break_hit.as_ref().is_some_and(|hit| hit.time != state.time || !state.initialised) {
                    self.break_hit = None;
                }
                // A state asked for while failed changes nothing: the error goes once the
                // session is going again.
                if self.status != SessionStatus::Failed {
                    self.error = None;
                }
                // Shown time jumped, as after Reset or going back. A state asked for comes at
                // shown time.
                if state.time != shown_before {
                    self.pace.clear();
                }
                self.marks.saw_state(state.time, state.initialised);
                self.details = Some(state.clone());
                self.details_stale = false;
            }
            SessionOutput::Status(status) => {
                let recovered = self.status == SessionStatus::Failed && *status != SessionStatus::Failed;
                if *status == SessionStatus::Advancing || recovered {
                    self.error = None;
                }
                self.status = *status;
                self.pace.clear();
                if *status != SessionStatus::Halted {
                    self.break_hit = None;
                }
                match self.trip {
                    Some(Trip::Sent) if *status == SessionStatus::Advancing => self.trip = Some(Trip::Racing),
                    Some(Trip::Racing) if *status != SessionStatus::Advancing => self.end_trip(),
                    _ => {}
                }
                if *status == SessionStatus::Advancing {
                    self.locating = false;
                }
            }
            SessionOutput::Error(error) => {
                self.error = Some(error.to_string());
                // Going there was refused, such as at the end time, so the trip never began.
                if self.trip == Some(Trip::Sent) {
                    self.end_trip();
                }
                self.locating = false;
            }
            SessionOutput::Occurrences(occurrences) => self.marks.saw_occurrences(occurrences),
            // The picture keeps them by MU.
            SessionOutput::Decisions(_) => {}
            // The code log takes them.
            SessionOutput::LogLines(_) | SessionOutput::FutureDropped(_) => {}
            SessionOutput::Performance(performance) => self.performance.observe(performance, wall),
            SessionOutput::Breakpoint(hit) => self.break_hit = Some(hit.clone()),
            SessionOutput::ShownTime(_) => {}
            SessionOutput::StepBackTarget { shown, to } => self.marks.saw_step_back_target(*shown, *to),
        }
        if self.status == SessionStatus::Advancing {
            self.note_pace(wall);
        }
        self.settle_until = self.settle_until.max(wall + SETTLE);
    }

    /// Notes that the window sent the session a command at wall time `wall`, so the answer gets
    /// drawn. A refused command's error goes, while a run error stays until Reset or going back.
    /// Any command also ends waiting to know where stepping back goes, since the user has moved on.
    pub fn commanded(&mut self, wall: Duration) {
        if !self.run_failed() {
            self.error = None;
        }
        self.locating = false;
        self.settle_until = self.settle_until.max(wall + SETTLE);
    }

    /// The speed asked for: simulation time per unit of wall time.
    pub fn speed(&self) -> f64 {
        self.speed
    }

    /// Asks for `speed`, kept within `MIN_SPEED` and `MAX_SPEED`, and returns what it became, for
    /// the session.
    pub fn set_speed(&mut self, speed: f64) -> f64 {
        self.speed = if speed.is_nan() { MIN_SPEED } else { speed.clamp(MIN_SPEED, MAX_SPEED) };
        self.pace.clear();
        self.speed
    }

    pub fn time_mode(&self) -> TimeMode {
        self.time_mode
    }

    pub fn set_time_mode(&mut self, mode: TimeMode) {
        self.time_mode = mode;
        self.pace.clear();
    }

    /// The speed playback actually reached over the last 2 s of wall time, when it fell behind
    /// the speed asked for. `None` while it keeps up, while halted, and until a second has passed
    /// since the speed or anything else changed.
    pub fn achieved_speed(&self) -> Option<f64> {
        let (&(first_wall, first_shown), &(last_wall, last_shown)) = (self.pace.front()?, self.pace.back()?);
        let wall = last_wall.saturating_sub(first_wall);
        if !self.animate || self.status != SessionStatus::Advancing || wall < ACHIEVED_MINIMUM {
            return None;
        }
        let achieved = last_shown.saturating_sub(first_shown).as_secs_f64() / wall.as_secs_f64();
        (achieved < BEHIND * self.speed).then_some(achieved)
    }

    fn note_pace(&mut self, wall: Duration) {
        let shown = self.picture.shown();
        match self.pace.back_mut() {
            // Everything read in one frame shares its wall time.
            Some(last) if last.0 == wall => last.1 = shown,
            _ => self.pace.push_back((wall, shown)),
        }
        while self.pace.front().is_some_and(|&(oldest, _)| oldest + ACHIEVED_WINDOW < wall) {
            self.pace.pop_front();
        }
    }

    /// Whether the run reported an error, so that only Reset or going back gets it going again.
    pub fn run_failed(&self) -> bool {
        self.status == SessionStatus::Failed
    }

    /// The end time, as last set.
    pub fn end_time(&self) -> Option<SimTime> {
        self.end_time
    }

    /// Notes the end time the window gave the session.
    pub fn set_end_time(&mut self, end: Option<SimTime>) {
        self.end_time = end;
    }

    /// The end time for `typed`, as the end time field takes it: later than shown time, in the
    /// form shown time is written, such as `30d`.
    pub fn end_time_target(&self, typed: &str) -> Result<SimTime, EndTimeProblem> {
        let end = parse_time(typed).ok_or(EndTimeProblem::NotATime)?;
        if end <= self.picture.shown() {
            return Err(EndTimeProblem::NotLater);
        }
        Ok(end)
    }

    /// Whether a changed model file is used at once: only with no run in progress, before Init or
    /// after Reset. Otherwise the run carries on with its model, and Reset uses the new one.
    pub fn reloads_now(&self) -> bool {
        !self.initialised && self.status == SessionStatus::Halted
    }

    /// Whether the model file changed during the run, so Reset will use the new model.
    pub fn model_changed(&self) -> bool {
        self.model_changed
    }

    pub fn set_model_changed(&mut self, changed: bool) {
        self.model_changed = changed;
    }

    /// Whether the seed can change now: only before Init or after Reset, since a run draws its
    /// random numbers from the seed from Init on.
    pub fn allows_seed(&self) -> bool {
        !self.initialised && self.status == SessionStatus::Halted
    }

    /// The time to go to for `typed`, as the Go to field takes it, in the form shown time is
    /// written: earlier goes back, later goes on. Before Init there is nothing to go back in.
    pub fn jump_target(&self, typed: &str) -> Result<SimTime, JumpProblem> {
        if self.fix_first().is_some() {
            return Err(JumpProblem::HasProblems);
        }
        let to = parse_time(typed).ok_or(JumpProblem::NotATime)?;
        if !self.initialised && to <= self.picture.shown() {
            return Err(JumpProblem::NotInitialised);
        }
        Ok(to)
    }

    /// Every object, indexed by id.
    pub fn objects(&self) -> &[ObjectView] {
        &self.objects
    }

    pub fn connections(&self) -> &[Connection] {
        &self.connections
    }

    pub fn picture(&self) -> &Picture {
        &self.picture
    }

    /// User code's log lines, those after shown time computed ahead.
    pub fn code_log(&self) -> &crabsim::code_log::CodeLog {
        &self.code_log
    }

    /// Which of the code log's lines the Log tab lists, by their place in it: every line up to
    /// shown time and the next few computed ahead of it, so the list's end, which it follows,
    /// stays at shown time however far ahead the run computes.
    pub fn log_listed(&self) -> std::ops::Range<usize> {
        let total = self.code_log.lines().len();
        0..total.min(self.code_log.shown_count() + LOG_AHEAD_LISTED)
    }

    /// The breakpoint on user code the session halted at, while it stands there.
    pub fn break_hit(&self) -> Option<&crabsim::BreakHit> {
        self.break_hit.as_ref()
    }

    /// How fast the run computes, and how much of it is code's, while the Performance window asks.
    pub fn performance(&self) -> &crate::performance::PerformanceView {
        &self.performance
    }

    /// The smallest rectangle on the floor holding every object whole.
    pub fn bounds(&self) -> Rect {
        let mut bounds = Rect { min: Point { x: f64::MAX, y: f64::MAX }, max: Point { x: f64::MIN, y: f64::MIN } };
        for corner in self.objects.iter().flat_map(ObjectView::corners) {
            bounds.min.x = bounds.min.x.min(corner.x);
            bounds.min.y = bounds.min.y.min(corner.y);
            bounds.max.x = bounds.max.x.max(corner.x);
            bounds.max.y = bounds.max.y.max(corner.y);
        }
        if self.objects.is_empty() {
            bounds = Rect { min: Point::default(), max: Point::default() };
        }
        bounds
    }

    pub fn shade(&self, id: u32) -> Shade {
        let Some(object) = self.picture.object(id) else { return Shade::Unknown };
        match object.interrupted() {
            Some(Interruption::Failed) => Shade::Failed,
            Some(Interruption::Stopped) => Shade::Stopped,
            Some(Interruption::Paused) => Shade::Paused,
            None => match object.process() {
                // A Buffer does no work: with MUs in it, it is holding.
                ProcessState::Processing if object.kind() == ObjectKind::Buffer => Shade::Holding,
                ProcessState::Processing => Shade::Busy,
                ProcessState::Blocked => Shade::Blocked,
                ProcessState::Idle => Shade::Idle,
                ProcessState::Receiving => Shade::Receiving,
                ProcessState::Loading => Shade::Loading,
                ProcessState::Unloading => Shade::Unloading,
                ProcessState::WaitingForParts => Shade::Idle,
            },
        }
    }

    pub fn status(&self) -> SessionStatus {
        self.status
    }

    pub fn shown_time(&self) -> String {
        format_time(self.picture.shown())
    }

    /// Whether there is a model to run: the window shows none until one is chosen.
    pub fn has_model(&self) -> bool {
        !self.objects.is_empty()
    }

    /// Whether there is a run that opening another model would end: from Init, or a run error,
    /// until Reset.
    pub fn run_in_progress(&self) -> bool {
        self.has_model() && (self.initialised || self.status == SessionStatus::Failed)
    }

    /// Whether a control would do anything now. None does without a model, or with one that has
    /// problems.
    pub fn allows(&self, control: Control) -> bool {
        if !self.has_model() || self.fix_first().is_some() {
            return false;
        }
        let failed = self.status == SessionStatus::Failed;
        match control {
            Control::Init => !self.initialised && !failed,
            Control::Start => self.status == SessionStatus::Halted,
            Control::Halt => self.status == SessionStatus::Advancing,
            Control::Reset => self.initialised || failed,
            Control::StepForward => self.initialised && self.status == SessionStatus::Halted,
            // Also out of a run error, and while advancing, which halts there.
            Control::StepBack => self.initialised,
        }
    }

    /// Shows an error that didn't come from the session, such as a refused operation, until the
    /// next command.
    pub fn show_error(&mut self, error: String) {
        self.error = Some(error);
    }

    /// The last error the session reported, until the run is reset, goes back or starts again.
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// Whether the window should keep drawing frames at wall time `wall`: always while shown time
    /// advances, and for a moment after anything happens. Otherwise nothing on screen changes,
    /// so a halted window costs nothing.
    pub fn wants_frames(&self, wall: Duration) -> bool {
        self.status == SessionStatus::Advancing || wall < self.settle_until
    }

    /// Lights up the objects named, such as those an agent's change touched, for `LIT_FOR` from
    /// wall time `wall`, so the user sees what changed (spec issue 174, PR 2). The window wakes
    /// itself for the frames while they fade, so `wants_frames` doesn't count them.
    pub fn light_up(&mut self, names: &[String], wall: Duration) {
        self.lit.retain(|&(_, until)| wall < until);
        for name in names {
            if let Some(id) = self.objects.iter().find(|object| &object.name == name).map(|object| object.id) {
                self.lit.retain(|&(lit, _)| lit != id);
                self.lit.push((id, wall + LIT_FOR));
            }
        }
    }

    /// The objects lit at wall time `wall`, each with how much of its light is left, from 1 as it
    /// lights up to 0 as it goes out.
    pub fn lit(&self, wall: Duration) -> Vec<(u32, f32)> {
        self.lit.iter().filter(|&&(_, until)| wall < until).map(|&(id, until)| (id, (until - wall).as_secs_f32() / LIT_FOR.as_secs_f32())).collect()
    }

    // ---------- MUs ----------

    /// Whether MUs are drawn: when zoomed in far enough, and while halted or advancing slowly
    /// enough to follow them. Otherwise objects show their state, and a count where readable.
    pub fn shows_mus(&self, camera: &Camera) -> bool {
        camera.pixels_per_metre >= MU_MIN_PIXELS_PER_METRE
            && (self.status != SessionStatus::Advancing || (self.animate && self.speed <= MU_MAX_SPEED))
    }

    /// Every MU to draw, each in the object that holds it, or none when MUs aren't shown. Each is
    /// a rectangle of its own footprint, turned with its holder, wherever it is. On a conveyor it
    /// is where its latest motion puts it at shown time, its rear an MU length behind its front,
    /// so one entering shows part of itself behind the start. In an object without geometry its
    /// place is visual only: the MUs share the object's footprint in a grid, each at its own size,
    /// or shrunk alike to fit when the object is too small for them. A move takes no time, so an
    /// MU is drawn in its new holder at once. A Buffer's MUs aren't drawn: it can hold any number,
    /// so it always shows a count.
    pub fn mu_markers(&self, camera: &Camera) -> Vec<MuMarker> {
        if !self.shows_mus(camera) {
            return Vec::new();
        }
        let now = self.picture.shown();
        let size = |mu: u32| self.mu_kinds.get(usize::from(self.picture.kind_of(mu))).copied().unwrap_or_default();
        let mut markers = Vec::new();
        for pictured in self.picture.objects().iter().filter(|pictured| !pictured.contents().is_empty() && pictured.kind() != ObjectKind::Buffer) {
            let holder = &self.objects[pictured.id() as usize];
            if let Some(shape) = holder.shape.as_ref().filter(|_| pictured.kind() == ObjectKind::Conveyor) {
                for motion in pictured.motion() {
                    let kind = self.mu_kinds.get(usize::from(motion.kind)).copied().unwrap_or_default();
                    // Turned at a cross conveyor, it lies crosswise, its width along the path.
                    let (length, width) = if motion.crosswise { (kind.width, kind.length) } else { (kind.length, kind.width) };
                    // Its centre's place along the path, turned the way the path heads there. One
                    // entering is still partly behind the start: it carries on straight back.
                    let centre = motion.front_at(now) - length / 2.0;
                    let (at, heading) = shape.at(centre.max(0.0));
                    let (sin, cos) = heading.to_radians().sin_cos();
                    let before = centre.min(0.0);
                    markers.push(MuMarker {
                        kind: usize::from(motion.kind),
                        mu: motion.mu_id,
                        holder: holder.id,
                        at: Point { x: holder.centre.x + at.x + cos * before, y: holder.centre.y + at.y + sin * before },
                        length,
                        width,
                        rotation_degrees: heading,
                        depth: 0,
                    });
                }
                continue;
            }
            // On a cross conveyor an MU's way is a leg from one side straight across: from its
            // entry side, or turned from the centre towards its exit, standing there to switch.
            if pictured.kind() == ObjectKind::CrossConveyor && !pictured.motion().is_empty() {
                for motion in pictured.motion() {
                    let kind = self.mu_kinds.get(usize::from(motion.kind)).copied().unwrap_or_default();
                    let (length, width) = if motion.crosswise { (kind.width, kind.length) } else { (kind.length, kind.width) };
                    let side = motion.from_side.unwrap_or(Side::Back);
                    let heading = side_heading(side.opposite());
                    let centre = motion.front_at(now) - length / 2.0;
                    let start = side_local(side, holder.length, holder.width);
                    let (sin, cos) = heading.to_radians().sin_cos();
                    let local = Point { x: start.x + cos * centre, y: start.y + sin * centre };
                    markers.push(MuMarker {
                        mu: motion.mu_id,
                        holder: holder.id,
                        at: holder.local_to_world(local),
                        length,
                        width,
                        rotation_degrees: holder.rotation_degrees + heading,
                        kind: usize::from(motion.kind),
                        depth: 0,
                    });
                }
                continue;
            }
            // On an Indexing table each MU is on its place.
            if let (Some(layout), Some(table)) = (holder.table, pictured.table()) {
                let room = 2.0 * holder.place_radius(layout.places) * MU_FILL;
                for (place, mu) in table.places.iter().enumerate() {
                    let Some(mu) = *mu else { continue };
                    let kind = size(mu);
                    let scale = (room / kind.length).min(room / kind.width).min(1.0);
                    let at = holder.place_spot(place as u16, layout.places);
                    markers.push(MuMarker {
                    mu,
                    holder: holder.id,
                    at,
                    length: kind.length * scale,
                    width: kind.width * scale,
                    rotation_degrees: holder.rotation_degrees,
                    kind: usize::from(self.picture.kind_of(mu)),
                    depth: 0,
                });
                }
                continue;
            }
            let contents = pictured.contents();
            let (cell_length, cell_width) = holder.mu_cell(contents.len());
            // One scale for all, so MUs of one kind look alike side by side.
            let scale = contents
                .iter()
                .map(|&mu| size(mu))
                .map(|kind| (MU_FILL * cell_length / kind.length).min(MU_FILL * cell_width / kind.width))
                .fold(1.0_f64, f64::min);
            for (&mu, at) in contents.iter().zip(holder.mu_spots(contents.len())) {
                let kind = size(mu);
                markers.push(MuMarker {
                    mu,
                    holder: holder.id,
                    at,
                    length: kind.length * scale,
                    width: kind.width * scale,
                    rotation_degrees: holder.rotation_degrees,
                    kind: usize::from(self.picture.kind_of(mu)),
                    depth: 0,
                });
            }
        }
        // Each carrier's load on it, and theirs in turn: a marker pushed is looked at for its
        // own load later in the same walk.
        if !self.carrier_places.is_empty() {
            let mut at = 0;
            while at < markers.len() {
                let carrier = markers[at];
                self.push_load(&carrier, &mut markers);
                at += 1;
            }
        }
        markers
    }

    /// The MUs the carrier `carrier` carries directly, each on its place (ADR 0036): its kind's
    /// x by y places spread along and across its footprint, a later layer on the same spot above
    /// the one before. Each is drawn at its own size, shrunk alike to fit its place when too
    /// big, so a carrier's load turns and moves with it, on a conveyor too.
    fn push_load(&self, carrier: &MuMarker, markers: &mut Vec<MuMarker>) {
        let load = self.picture.load_of(carrier.mu);
        if load.is_empty() {
            return;
        }
        let Some([x, y, _]) = self.carrier_places.get(carrier.kind).copied().flatten() else { return };
        let (cell_length, cell_width) = (carrier.length / f64::from(x), carrier.width / f64::from(y));
        let size = |mu: u32| self.mu_kinds.get(usize::from(self.picture.kind_of(mu))).copied().unwrap_or_default();
        let scale = load
            .iter()
            .map(|&(_, mu)| size(mu))
            .map(|kind| (MU_FILL * cell_length / kind.length).min(MU_FILL * cell_width / kind.width))
            .fold(1.0_f64, f64::min);
        let (sin, cos) = carrier.rotation_degrees.to_radians().sin_cos();
        for &(place, mu) in load {
            let in_layer = place % (x * y);
            let layer = place / (x * y);
            let along = (f64::from(in_layer % x) + 0.5) * cell_length - carrier.length / 2.0;
            let across = (f64::from(in_layer / x) + 0.5) * cell_width - carrier.width / 2.0;
            let kind = size(mu);
            markers.push(MuMarker {
                mu,
                holder: carrier.holder,
                at: Point { x: carrier.at.x + cos * along - sin * across, y: carrier.at.y + sin * along + cos * across },
                length: kind.length * scale,
                width: kind.width * scale,
                rotation_degrees: carrier.rotation_degrees,
                kind: usize::from(self.picture.kind_of(mu)),
                depth: carrier.depth + 1 + layer,
            });
        }
    }

    /// Which way each conveyor goes, as arrows along it: one about every 4 m, each across the
    /// middle of its stretch, the way its MUs travel.
    pub fn belt_directions(&self) -> Vec<(Point, Point)> {
        let mut arrows = Vec::new();
        for belt in self.objects.iter() {
            let Some(shape) = &belt.shape else { continue };
            let length = shape.length();
            let count = (length / 4.0).round().max(1.0);
            let stretch = length / count;
            let half = (stretch * 0.3).min(0.6);
            let world = |along: f64| {
                let at = shape.at(along).0;
                Point { x: belt.centre.x + at.x, y: belt.centre.y + at.y }
            };
            for piece in 0..count as usize {
                let middle = (piece as f64 + 0.5) * stretch;
                arrows.push((world(middle - half), world(middle + half)));
            }
        }
        arrows
    }

    /// The labels drawn along each conveyor, on the floor: its rises, its helices' turns and
    /// rises, and its ends' heights where they aren't 0.
    pub fn path_labels(&self) -> Vec<(Point, &str)> {
        self.objects
            .iter()
            .filter_map(|object| Some((object, object.shape.as_ref()?)))
            .flat_map(|(object, shape)| shape.labels.iter().map(move |(at, text)| (Point { x: object.centre.x + at.x, y: object.centre.y + at.y }, text.as_str())))
            .collect()
    }

    /// How many MUs each object holds, for the objects holding any, where a count can be read:
    /// every object where MUs aren't drawn, and a Buffer always.
    pub fn counts(&self, camera: &Camera) -> Vec<(u32, usize)> {
        if label_size(camera).is_none() {
            return Vec::new();
        }
        let drawn = self.shows_mus(camera);
        self.picture
            .objects()
            .iter()
            .filter(|pictured| !pictured.contents().is_empty() && (!drawn || pictured.kind() == ObjectKind::Buffer))
            .map(|pictured| (pictured.id(), pictured.contents().len()))
            .collect()
    }

    // ---------- Selecting and inspecting ----------

    /// The object whose footprint holds `floor`, if any. Where footprints overlap, the one added
    /// to the model last, which is drawn on top.
    pub fn object_at(&self, floor: Point) -> Option<u32> {
        self.objects.iter().rev().find(|object| object.holds(floor)).map(|object| object.id)
    }

    /// Draws the object with its centre at `centre`, and its connections with it, such as while
    /// the user drags it. The model file changes only when the window saves the move.
    pub fn move_object(&mut self, id: u32, centre: Point) {
        let Some(object) = self.objects.get_mut(id as usize) else { return };
        object.centre = centre;
        let objects = &self.objects;
        for connection in self.connections.iter_mut().filter(|connection| connection.from == id || connection.to == id) {
            let (from, to) = (&objects[connection.from as usize], &objects[connection.to as usize]);
            connection.start = from.leaving_towards(to.centre);
            connection.end = to.entering_from(from.centre);
        }
    }

    /// Selects the object, or nothing, which unselects any connection too.
    pub fn select(&mut self, id: Option<u32>) {
        self.selection = id.filter(|&id| (id as usize) < self.objects.len()).into_iter().collect();
        self.selected_connection = None;
    }

    /// Adds the object to the selection, or takes it away if it's there, as Ctrl+click does.
    pub fn toggle(&mut self, id: u32) {
        if (id as usize) >= self.objects.len() {
            return;
        }
        match self.selection.iter().position(|&selected| selected == id) {
            Some(place) => {
                self.selection.remove(place);
            }
            None => self.selection.push(id),
        }
        self.selected_connection = None;
    }

    /// Selects every object whose centre lies in the rectangle between two corners, as dragging
    /// one on the canvas does, in model order.
    pub fn select_within(&mut self, corner: Point, opposite: Point) {
        let (low_x, high_x) = (corner.x.min(opposite.x), corner.x.max(opposite.x));
        let (low_y, high_y) = (corner.y.min(opposite.y), corner.y.max(opposite.y));
        self.selection = self
            .objects
            .iter()
            .filter(|object| (low_x..=high_x).contains(&object.centre.x) && (low_y..=high_y).contains(&object.centre.y))
            .map(|object| object.id)
            .collect();
        self.selected_connection = None;
    }

    /// Every object selected.
    pub fn selection(&self) -> &[u32] {
        &self.selection
    }

    /// The object after `from` in model order, or before it `backwards`, going round, as Tab
    /// and Shift+Tab step through them. From nothing, the first, or the last.
    pub fn next_object(&self, from: Option<u32>, backwards: bool) -> Option<u32> {
        let count = self.objects.len() as u32;
        if count == 0 {
            return None;
        }
        Some(match (from.filter(|&id| id < count), backwards) {
            (None, false) => 0,
            (None, true) => count - 1,
            (Some(id), false) => (id + 1) % count,
            (Some(id), true) => (id + count - 1) % count,
        })
    }

    /// Selects the connection from and to these objects, or nothing, which unselects any object
    /// too. One the model hasn't selects nothing.
    pub fn select_connection(&mut self, connection: Option<(u32, u32)>) {
        self.selected_connection = connection.filter(|&(from, to)| self.connections.iter().any(|c| c.from == from && c.to == to));
        self.selection.clear();
    }

    pub fn selected_connection(&self) -> Option<(u32, u32)> {
        self.selected_connection
    }

    /// The connection whose line passes within `within` metres of `floor`, the nearest if more
    /// do, such as for a click on its arrow. The window gives `within` from the zoom, so a line is
    /// as easy to hit however close the view is.
    pub fn connection_at(&self, floor: Point, within: f64) -> Option<(u32, u32)> {
        self.connections
            .iter()
            .map(|connection| (distance_to_segment(floor, connection.start, connection.end), connection))
            .filter(|(distance, _)| *distance <= within)
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, connection)| (connection.from, connection.to))
    }

    /// Where the object's connect handle is: just past the middle of its outgoing side, the side
    /// its own x axis points to. Dragging from it to another object connects the two. `None` for
    /// a Drain, which passes no MU on, and while a run is in progress.
    pub fn handle_of(&self, id: u32) -> Option<Point> {
        let object = self.objects.get(id as usize).filter(|object| object.kind != ObjectKind::Drain)?;
        if !self.allows_building() {
            return None;
        }
        // Just past a conveyor's end, the way its MUs leave.
        if let Some(last) = object.shape.as_ref().and_then(|shape| shape.points.last()) {
            let (sin, cos) = last.heading_degrees.to_radians().sin_cos();
            return Some(Point { x: object.centre.x + last.at.x + cos * HANDLE_GAP, y: object.centre.y + last.at.y + sin * HANDLE_GAP });
        }
        Some(object.local_to_world(Point { x: object.length / 2.0 + HANDLE_GAP, y: 0.0 }))
    }

    /// The object whose connect handle is within `within` metres of `floor`, the nearest if more
    /// are. The window gives `within` from the zoom, as for `connection_at`.
    pub fn handle_at(&self, floor: Point, within: f64) -> Option<u32> {
        self.objects
            .iter()
            .filter_map(|object| {
                let handle = self.handle_of(object.id)?;
                let distance = ((handle.x - floor.x).powi(2) + (handle.y - floor.y).powi(2)).sqrt();
                (distance <= within).then_some((distance, object.id))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, id)| id)
    }

    /// Whether the model can be built on now: only with no run in progress, before Init or after
    /// Reset, as with changing attributes. During a run the window says "Reset first to change the
    /// model".
    pub fn allows_building(&self) -> bool {
        self.reloads_now()
    }

    /// What Delete does with what is selected: removes a connection at once, or an instance,
    /// which first names the connections going with it. `None` with nothing selected or a run in
    /// progress.
    pub fn deletion(&self) -> Option<Deletion> {
        if !self.allows_building() {
            return None;
        }
        let name = |id: u32| self.objects[id as usize].name.clone();
        if let Some((from, to)) = self.selected_connection {
            return Some(Deletion::Connection { from: name(from), to: name(to) });
        }
        let touching = |c: &&Connection| self.selection.contains(&c.from) || self.selection.contains(&c.to);
        let connections: Vec<(String, String)> = self.connections.iter().filter(touching).map(|c| (name(c.from), name(c.to))).collect();
        match self.selection.as_slice() {
            [] => None,
            [id] => Some(Deletion::Instance { name: name(*id), connections }),
            several => {
                let mut ids = several.to_vec();
                ids.sort_unstable();
                Some(Deletion::Instances { names: ids.into_iter().map(name).collect(), connections })
            }
        }
    }

    /// The id of the object with this stream, if the model has one.
    pub fn id_of_stream(&self, stream: u64) -> Option<u32> {
        self.objects.iter().find(|object| object.stream == stream).map(|object| object.id)
    }

    /// The object selected, when exactly one is.
    pub fn selected(&self) -> Option<u32> {
        match self.selection.as_slice() {
            [id] => Some(*id),
            _ => None,
        }
    }

    /// What hovering over an object on the canvas says: its name and the state it shows, such as
    /// "Station 5a: Failed".
    pub fn hover_text(&self, id: u32) -> String {
        let name = self.objects.get(id as usize).map_or("An unknown object", |object| object.name.as_str());
        match self.placeholder(id) {
            Some(why) => format!("{name}: {}", why_placeholder(why)),
            None => format!("{name}: {}", self.shade(id).label()),
        }
    }

    /// What the inspector says about the selected object.
    pub fn inspection(&self) -> Option<Inspection> {
        self.inspection_of(self.selected()?)
    }

    /// What the inspector says about any object, by id, selected or not. `None` for an id the
    /// model doesn't have.
    pub fn inspection_of(&self, id: u32) -> Option<Inspection> {
        let object = self.objects.get(id as usize)?;
        let pictured = self.picture.object(id);
        let state = match pictured {
            None => "No state yet",
            Some(pictured) if pictured.is_interrupted() => "Interrupted",
            Some(pictured) => match pictured.process() {
                ProcessState::Processing if object.kind == ObjectKind::Buffer => "Holding",
                ProcessState::Processing => "Busy",
                ProcessState::Blocked => "Blocked",
                ProcessState::Idle if object.kind == ObjectKind::Conveyor => "Empty",
                ProcessState::Idle => "Idle",
                ProcessState::Receiving => "Receiving",
                ProcessState::Loading => "Loading",
                ProcessState::Unloading => "Unloading",
                ProcessState::WaitingForParts => "Waiting for parts",
            },
        };
        let blocked = pictured.filter(|pictured| pictured.process() == ProcessState::Blocked).map(|pictured| {
            let holding = match pictured.contents() {
                // Which of a Buffer's MUs goes next is its exit strategy's business.
                [_, ..] if object.kind == ObjectKind::Buffer => match pictured.contents().len() {
                    1 => "Holding 1 MU".to_string(),
                    several => format!("Holding {several} MUs"),
                },
                [mu, ..] => format!("Holding MU {mu}"),
                [] => "Holding nothing".to_string(),
            };
            let successors: Vec<String> = pictured
                .successors()
                .iter()
                .map(|&successor| format!("{} {}", self.objects[successor as usize].name, doing(self.shade(successor))))
                .collect();
            format!("{holding}: {}", successors.join(", "))
        });
        let interrupted_by = pictured
            .map(|pictured| pictured.interruptions())
            .unwrap_or_default()
            .iter()
            .map(|interruption| {
                let mut line = format!("{} since {}", cause_name(interruption.cause), format_time(interruption.since));
                // Which profiles it failed for, named from the last full state.
                if interruption.cause == crabsim::Interruption::Failed
                    && let (Some(pictured), Some(state)) = (pictured, self.details.as_ref())
                    && let Some(reported) = state.objects.iter().find(|reported| reported.id == id)
                {
                    let names: Vec<&str> = pictured
                        .failing()
                        .iter()
                        .filter_map(|&index| reported.failure_profiles.iter().find(|profile| profile.index == index).map(|profile| profile.name.as_str()))
                        .collect();
                    if !names.is_empty() {
                        line += &format!(": {}", names.join(", "));
                    }
                }
                line
            })
            .collect();
        let offered = self.initialised && !self.run_failed();
        let loads = match pictured {
            Some(pictured) if !self.carrier_places.is_empty() => pictured
                .contents()
                .iter()
                .take(HOLDS_LISTED)
                .map(|&mu| (mu, self.picture.load_of(mu).iter().map(|&(_, carried)| carried).collect::<Vec<u32>>()))
                .filter(|(_, carried)| !carried.is_empty())
                .collect(),
            _ => Vec::new(),
        };
        Some(Inspection {
            id,
            kind: object.kind,
            name: object.name.clone(),
            state,
            contents: pictured.map(|pictured| pictured.contents().to_vec()).unwrap_or_default(),
            loads,
            remaining: pictured.and_then(|pictured| pictured.remaining(self.picture.shown())),
            blocked,
            interrupted_by,
            details: self.details_of(id),
            ends: self.end_fits(id),
            interventions: pictured.filter(|_| offered).map(|pictured| {
                let on = |cause| pictured.interruptions().iter().any(|interruption| interruption.cause == cause);
                Offered { paused: on(Interruption::Paused), stopped: on(Interruption::Stopped) }
            }),
        })
    }

    fn details_of(&self, id: u32) -> Option<Details> {
        let state = self.details.as_ref().filter(|state| state.initialised)?;
        let object = state.objects.iter().find(|object| object.id == id)?;
        Some(Details {
            as_of: state.time,
            process_time: object.process_time,
            configured_process_time: object.configured_process_time,
            waiting: object.blocked_predecessors.iter().map(|&id| self.objects[id as usize].name.clone()).collect(),
            statistics: object.statistics,
            statistics_since: state.statistics_since,
            limited: object.capacity != crabsim::Capacity::Unlimited,
            capacity: object.capacity.limit(),
            fill: object.fill.as_deref().cloned(),
            belt: object.belt.as_deref().copied(),
            failure_profiles: object.failure_profiles.clone(),
            plan: object.plan,
            cross: object.cross.as_deref().copied(),
        })
    }

    /// Whether the window should ask the session for a full state at wall time `wall`: only while
    /// something is watched (the selection, an instance in `watch`, or the results), at most twice
    /// a second, and only when the last one may be out of date. Everything watched shares the one
    /// request. So a halted window asks once, and again only after something changes.
    pub fn wants_state(&self, wall: Duration) -> bool {
        let out_of_date = self.details_stale
            || self.details.as_ref().is_none_or(|state| state.time != self.picture.shown() || !state.initialised);
        (self.selected().is_some() || !self.watched.is_empty() || self.statistics_open)
            && self.initialised
            && out_of_date
            && self.last_request.is_none_or(|last| wall >= last + DETAILS_INTERVAL)
    }

    /// A figure of the run at its last full state, by object id, as the results store names it,
    /// such as `working_share` or `mus_in`. `None` until a full state arrives after Init, and
    /// `None` for an object without it, such as a share before any time was measured.
    pub fn live_figure(&self, figure: &str) -> Option<Vec<Option<f64>>> {
        let state = self.details.as_ref().filter(|state| state.initialised)?;
        let mut values = vec![None; self.objects.len()];
        for object in &state.objects {
            let statistics = &object.statistics;
            let measured = statistics.measured_time().as_millis() as f64;
            let share = |time: SimTime| (measured > 0.0).then(|| time.as_millis() as f64 / measured);
            let value = match figure {
                "working_share" => share(statistics.time_busy),
                "working_full_share" => share(statistics.time_busy_full()),
                "working_not_full_share" => share(statistics.time_busy_not_full),
                "working_partly_blocked_share" => share(statistics.time_busy_partly_blocked),
                "blocked_share" => share(statistics.time_blocked),
                "idle_share" => share(statistics.time_idle),
                "failed_share" => share(statistics.time_failed),
                "receiving_share" => share(statistics.time_receiving),
                "loading_share" => share(statistics.time_loading),
                "unloading_share" => share(statistics.time_unloading),
                "mus_in" => Some(statistics.mus_in as f64),
                "mus_out" => Some(statistics.mus_out as f64),
                _ => None,
            };
            if let Some(slot) = values.get_mut(object.id as usize) {
                *slot = value;
            }
        }
        Some(values)
    }

    /// Sets which instances are being watched besides the selection, such as by an object window,
    /// so full states are asked for while there are any. It replaces the earlier set, so it is
    /// called with what is open each frame.
    pub fn watch(&mut self, ids: &[u32]) {
        self.watched.clear();
        self.watched.extend_from_slice(ids);
    }

    /// Notes whether the statistics window is open, so full states are asked for while it is.
    pub fn set_statistics_open(&mut self, open: bool) {
        self.statistics_open = open;
    }

    /// What the statistics window shows: each Drain's throughput and lead time, every Station's shares
    /// of time, and the likely bottleneck, from the last full state of the run. `None` until one
    /// has arrived after Init.
    pub fn results(&self) -> Option<Results> {
        let state = self.details.as_ref().filter(|state| state.initialised)?;
        let periods = state.periods.as_ref();
        // Each object's period figures, once enough periods are complete to give intervals.
        let figures = |id: u32| periods.filter(|periods| periods.complete >= MIN_PERIODS)?.objects.get(id as usize).copied();
        let mut shares = Vec::new();
        let mut drains = Vec::new();
        let mut stations = Vec::new();
        let mut buffers = Vec::new();
        let mut conveyors = Vec::new();
        let mut crosses = Vec::new();
        let mut with_capacity = false;
        let mut with_receiving = false;
        let mut with_handling = false;
        let mut with_plans = false;
        for object in &state.objects {
            let Some(view) = self.objects.get(object.id as usize) else { continue };
            let statistics = &object.statistics;
            let measured = statistics.measured_time().as_millis() as f64;
            let share = |time: SimTime| if measured > 0.0 { time.as_millis() as f64 / measured } else { 0.0 };
            let built_in = crate::help::built_in(view.kind);
            shares.push(Shares {
                name: view.name.clone(),
                built_in: built_in.to_string(),
                working: share(statistics.time_busy),
                working_full: share(statistics.time_busy_full()),
                blocked: share(statistics.time_blocked),
                idle: share(statistics.time_idle),
                failed: share(statistics.time_failed),
                paused: share(statistics.time_paused),
                handling: share(statistics.time_loading + statistics.time_unloading),
            });
            with_handling |= statistics.time_loading + statistics.time_unloading > SimTime::ZERO;
            with_capacity |= view.kind == ObjectKind::Station && object.capacity.limit() > 1;
            with_receiving |= view.kind == ObjectKind::Station && statistics.time_receiving > SimTime::ZERO;
            let plan = object.plan.unwrap_or_default();
            with_plans |= view.kind == ObjectKind::Station && plan.on_plan + plan.off_plan > 0;
            let intervals = || {
                figures(object.id).and_then(|figures| {
                    Some(StationIntervals {
                        busy: Interval::of(figures.busy)?,
                        busy_full: Interval::of(figures.busy_full)?,
                        blocked: Interval::of(figures.blocked)?,
                        idle: Interval::of(figures.idle)?,
                        interrupted: Interval::of(figures.interrupted)?,
                        full_or_interrupted: Interval::of(figures.full_or_interrupted)?,
                    })
                })
            };
            match view.kind {
                ObjectKind::Drain => drains.push(DrainResult {
                    id: object.id,
                    name: view.name.clone(),
                    mus_in: statistics.mus_in,
                    throughput_per_hour: statistics.mus_per_hour(),
                    mean_lead_time: statistics.lead_time_mean(),
                    throughput_interval: figures(object.id).and_then(|figures| Interval::of(figures.mus_in_per_hour)),
                }),
                ObjectKind::Buffer => buffers.push(BufferResult {
                    id: object.id,
                    name: view.name.clone(),
                    mean: statistics.average_contents(),
                    median: object.fill.as_deref().map_or_else(|| "–".to_string(), median_text),
                    most: statistics.max_contents,
                    full: (object.capacity != crabsim::Capacity::Unlimited).then(|| share(statistics.time_full)),
                }),
                ObjectKind::Station => stations.push(StationResult {
                    id: object.id,
                    name: view.name.clone(),
                    busy: share(statistics.time_busy),
                    busy_full: share(statistics.time_busy_full()),
                    blocked: share(statistics.time_blocked),
                    idle: share(statistics.time_idle),
                    failed: share(statistics.time_failed),
                    paused: share(statistics.time_paused),
                    receiving: share(statistics.time_receiving),
                    loading: share(statistics.time_loading),
                    unloading: share(statistics.time_unloading),
                    on_plan: plan.on_plan,
                    off_plan: plan.off_plan,
                    intervals: intervals(),
                }),
                ObjectKind::CrossConveyor => crosses.push(CrossResult {
                    id: object.id,
                    name: view.name.clone(),
                    busy: share(statistics.time_busy),
                    switching: object.cross.as_deref().map_or(0.0, |cross| share(cross.time_switching)),
                    blocked: share(statistics.time_blocked),
                    idle: share(statistics.time_idle),
                    interrupted: share(statistics.time_failed + statistics.time_paused),
                    mus_out: object.cross.as_deref().map_or([0; 4], |cross| cross.mus_out),
                    intervals: intervals(),
                }),
                ObjectKind::Conveyor => conveyors.push(ConveyorResult {
                    id: object.id,
                    name: view.name.clone(),
                    busy: share(statistics.time_busy),
                    busy_full: share(statistics.time_busy_full()),
                    blocked: share(statistics.time_blocked),
                    idle: share(statistics.time_idle),
                    interrupted: share(statistics.time_failed + statistics.time_paused),
                    mean_mus: statistics.average_contents(),
                    most: statistics.max_contents,
                    length_taken: object.belt.as_deref().and_then(|belt| belt.mean_share_taken(statistics.measured_time())),
                    mean_crossing: object.belt.as_deref().and_then(|belt| belt.crossing_mean()),
                    longest_crossing: object.belt.as_deref().map_or(SimTime::ZERO, |belt| belt.crossing_max),
                    intervals: intervals(),
                }),
                _ => {}
            }
        }
        let connections: Vec<(String, String)> = self
            .connections
            .iter()
            .map(|connection| (self.objects[connection.from as usize].name.clone(), self.objects[connection.to as usize].name.clone()))
            .collect();
        let bottleneck = likely_bottleneck(&shares, &connections);
        let full_or_interrupted = |name: &str| {
            let intervals = match stations.iter().find(|station| station.name == name) {
                Some(station) => station.intervals,
                None => match conveyors.iter().find(|conveyor| conveyor.name == name) {
                    Some(conveyor) => conveyor.intervals,
                    None => crosses.iter().find(|cross| cross.name == name)?.intervals,
                },
            };
            intervals.map(|intervals| intervals.full_or_interrupted)
        };
        let too_close = bottleneck.as_ref().and_then(|likely| {
            let (runner_up, _) = likely.ranking.get(1)?;
            full_or_interrupted(&likely.instance)?.overlaps(&full_or_interrupted(runner_up)?).then(|| runner_up.clone())
        });
        let short_against = periods
            .and_then(|periods| Some((periods.length, self.longest_failure_time?)))
            .filter(|&(length, longest)| length < longest.times(PERIOD_FAILURE_FACTOR))
            .map(|(_, longest)| longest);
        let gridlocks = crabsim::findings::gridlocks(state)
            .into_iter()
            .map(|gridlock| GridlockResult {
                objects: gridlock.objects.iter().filter_map(|&id| Some((id, self.objects.get(id as usize)?.name.clone()))).collect(),
                mus: gridlock.mus,
            })
            .collect();
        Some(Results {
            gridlocks,
            as_of: state.time,
            since: state.statistics_since,
            drains,
            stations,
            with_capacity,
            with_receiving,
            with_handling,
            with_plans,
            buffers,
            conveyors,
            crosses,
            bottleneck,
            periods: periods.map(|periods| PeriodsSoFar { length: periods.length, complete: periods.complete }),
            too_close,
            short_against,
        })
    }

    /// When the results are from, as the statistics window says it: whole seconds while the run is
    /// advancing, and to the millisecond once it stands still.
    pub fn results_time(&self, results: &Results) -> String {
        match self.status {
            SessionStatus::Advancing => format_time(results.as_of),
            _ => format_time_exact(results.as_of),
        }
    }

    /// Notes that the window asked the session for a full state at wall time `wall`, so the
    /// answer gets drawn.
    pub fn state_requested(&mut self, wall: Duration) {
        self.last_request = Some(wall);
        self.settle_until = self.settle_until.max(wall + SETTLE);
    }

    // ---------- Interventions ----------

    /// Notes that the window sent `intervention` on object `object` at wall time `wall`. It takes
    /// effect at shown time, and leaves a mark there.
    pub fn intervened(&mut self, object: u32, intervention: Intervention, wall: Duration) {
        self.marks.add(self.picture.shown(), object, intervention);
        self.details_stale = true;
        self.commanded(wall);
    }

    /// Every intervention still in the run, oldest first.
    pub fn marks(&self) -> &[Mark] {
        self.marks.all()
    }

    /// What Reset would keep or drop: each object's last process time set during the run, where it
    /// differs from the one configured, in id order. Pauses and stops are momentary, so
    /// they are never among them. The marks mirror the session's log, so this holds at shown time.
    pub fn changes(&self) -> Vec<Change> {
        let mut last: std::collections::BTreeMap<u32, SimTime> = std::collections::BTreeMap::new();
        for mark in self.marks.all() {
            if let Intervention::SetProcessTime(time) = mark.intervention {
                last.insert(mark.object, time);
            }
        }
        let configured = |id: u32| {
            self.details.as_ref()?.objects.iter().find(|object| object.id == id)?.configured_process_time
        };
        last.into_iter()
            .filter(|&(id, time)| configured(id) != Some(time))
            .map(|(id, time)| Change {
                object: id,
                name: self.objects[id as usize].name.clone(),
                attribute: "process_time",
                value: time,
            })
            .collect()
    }

    /// What a mark stands for, such as "Pause on Station 1".
    pub fn describe(&self, mark: &Mark) -> String {
        let what = match mark.intervention {
            Intervention::Pause => "Pause".to_string(),
            Intervention::Resume => "Resume".to_string(),
            Intervention::Stop => "Stop".to_string(),
            Intervention::EndStop => "End of stop".to_string(),
            Intervention::SetProcessTime(time) => format!("process_time {}", format_time_exact(time)),
        };
        let name = self.objects.get(mark.object as usize).map_or("an unknown object", |object| object.name.as_str());
        format!("{what} on {name}")
    }

    /// How many interventions going back to `to` would drop: those after it.
    pub fn lost_going_back(&self, to: SimTime) -> usize {
        self.marks.lost_going_back(to)
    }

    /// What pressing Step back should do now. It asks only when stepping back drops an
    /// intervention, and has to find out where it goes only when there are interventions and the
    /// view didn't see that instant arrive, or shown time is still moving.
    pub fn step_back(&self) -> StepBack {
        if self.marks.all().is_empty() {
            return StepBack::Now;
        }
        let known = match self.status {
            SessionStatus::Advancing => None,
            SessionStatus::Halted | SessionStatus::ReachedEnd | SessionStatus::Failed => self.marks.step_back_target(self.picture.shown()),
        };
        match known {
            Some(to) => self.decide_step_back(to),
            None => StepBack::Locate,
        }
    }

    /// Notes that the window asked the session where stepping back goes, after `commanded`.
    pub fn locating_step_back(&mut self) {
        self.locating = true;
    }

    /// Once the session has said where stepping back goes, what to do: `Now` or `Confirm`. `None`
    /// while still waiting, or if nothing is awaited, as after any other command.
    pub fn located_step_back(&mut self) -> Option<StepBack> {
        if !self.locating || self.status == SessionStatus::Advancing {
            return None;
        }
        let to = self.marks.step_back_target(self.picture.shown())?;
        self.locating = false;
        Some(self.decide_step_back(to))
    }

    fn decide_step_back(&self, to: Option<SimTime>) -> StepBack {
        match to {
            Some(to) if self.lost_going_back(to) > 0 => StepBack::Confirm(to),
            _ => StepBack::Now,
        }
    }
}

/// What an object is doing, as said after its name.
impl Shade {
    /// The colour a state is drawn in.
    pub fn of(state: State) -> Shade {
        match state {
            State::Busy => Shade::Busy,
            State::Holding => Shade::Holding,
            State::Blocked => Shade::Blocked,
            State::Idle => Shade::Idle,
            State::Failed => Shade::Failed,
            State::Stopped => Shade::Stopped,
            State::Paused => Shade::Paused,
            State::Receiving => Shade::Receiving,
            State::Loading => Shade::Loading,
            State::Unloading => Shade::Unloading,
            // Counted as idle in the statistics (ADR 0036).
            State::WaitingForParts => Shade::Idle,
        }
    }

    /// The state it shows, such as "Stopped", or that there is none before Init.
    pub fn label(self) -> &'static str {
        match self {
            Shade::Unknown => "no state yet, before Init",
            Shade::Idle => State::Idle.label(),
            Shade::Busy => State::Busy.label(),
            Shade::Holding => State::Holding.label(),
            Shade::Blocked => State::Blocked.label(),
            Shade::Paused => State::Paused.label(),
            Shade::Failed => State::Failed.label(),
            Shade::Stopped => State::Stopped.label(),
            Shade::Receiving => State::Receiving.label(),
            Shade::Loading => State::Loading.label(),
            Shade::Unloading => State::Unloading.label(),
        }
    }
}

/// The one colour of each state, wherever crabsim shows it: on the canvas, in the help and in any
/// chart later, as red, green and blue from 0 to 1. Fixed for the whole app, so a colour always
/// means the same state.
pub fn rgb(shade: Shade) -> [f32; 3] {
    // Each at least 3:1 against the canvas's ground (`theme::CANVAS`), kept apart by lightness as
    // well as hue, so the states that matter most (busy, blocked, failed, idle) stay apart for
    // the common colour blindnesses (spec issue 297, PR 1).
    match shade {
        Shade::Unknown => [0.380, 0.416, 0.459],
        Shade::Idle => [0.557, 0.576, 0.596],
        Shade::Busy => [0.302, 0.725, 0.337],
        Shade::Holding => [0.447, 0.702, 0.867],
        Shade::Blocked => [0.988, 0.773, 0.208],
        Shade::Paused => [0.251, 0.380, 0.859],
        Shade::Failed => [0.918, 0.235, 0.196],
        Shade::Stopped => [0.722, 0.188, 0.173],
        Shade::Receiving => [0.722, 0.384, 0.824],
        // Greens beside Busy's, since handling is part of a Station's busy time: a lighter one
        // loading, a darker one unloading (ADR 0034).
        Shade::Loading => [0.408, 0.867, 0.722],
        Shade::Unloading => [0.192, 0.545, 0.369],
    }
}

fn doing(shade: Shade) -> &'static str {
    match shade {
        Shade::Unknown => "has no state yet",
        Shade::Idle => "is idle",
        Shade::Busy => "is busy",
        Shade::Holding => "is holding MUs",
        Shade::Blocked => "is blocked",
        Shade::Paused => "is paused",
        Shade::Failed => "has failed",
        Shade::Stopped => "is stopped",
        Shade::Receiving => "is receiving an MU from a conveyor or a Station unloading",
        Shade::Loading => "is loading an MU",
        Shade::Unloading => "is unloading an MU",
    }
}

fn cause_name(cause: Interruption) -> &'static str {
    match cause {
        Interruption::Failed => "Failure",
        Interruption::Stopped => "Stop",
        Interruption::Paused => "Pause",
    }
}

impl ObjectView {
    fn corners(&self) -> Vec<Point> {
        self.outline(0.0)
    }

    /// The footprint's outline, grown by `margin` metres on every side, going round: a
    /// conveyor's band along its path, or anything else's rectangle.
    pub fn outline(&self, margin: f64) -> Vec<Point> {
        if let Some(shape) = &self.shape {
            return shape.band(shape.width / 2.0 + margin).into_iter().map(|at| Point { x: self.centre.x + at.x, y: self.centre.y + at.y }).collect();
        }
        let (half_length, half_width) = (self.length / 2.0 + margin, self.width / 2.0 + margin);
        [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)]
            .map(|(sx, sy)| self.local_to_world(Point { x: sx * half_length, y: sy * half_width }))
            .to_vec()
    }

    /// How far down its footprint reaches on the floor, for its name drawn beneath it.
    pub fn lowest(&self) -> f64 {
        self.corners().iter().map(|corner| corner.y).fold(f64::MAX, f64::min)
    }

    /// Its footprint's outline as dashes, each a start and an end, a side beginning and ending with
    /// one so its corners show.
    pub fn dashed_outline(&self) -> Vec<(Point, Point)> {
        let corners = self.outline(0.0);
        let mut dashes = Vec::new();
        for (at, &from) in corners.iter().enumerate() {
            let to = corners[(at + 1) % corners.len()];
            // An odd number of pieces, every other one drawn.
            let pieces = ((distance(from, to) / DASH) as usize).clamp(3, 101) | 1;
            let along = |piece: usize| {
                let share = piece as f64 / pieces as f64;
                Point { x: from.x + (to.x - from.x) * share, y: from.y + (to.y - from.y) * share }
            };
            dashes.extend((0..pieces).step_by(2).map(|piece| (along(piece), along(piece + 1))));
        }
        dashes
    }

    /// Half how wide and how tall its footprint is on the floor, as turned.
    pub fn half_extent(&self) -> Point {
        let (sin, cos) = self.rotation_degrees.to_radians().sin_cos();
        Point { x: (cos.abs() * self.length + sin.abs() * self.width) / 2.0, y: (sin.abs() * self.length + cos.abs() * self.width) / 2.0 }
    }

    /// The corner of its footprint that lies furthest up and to the left on the floor.
    pub fn top_left(&self) -> Point {
        let corners = self.corners();
        corners.into_iter().max_by(|a, b| (a.y - a.x).total_cmp(&(b.y - b.x))).unwrap_or(self.centre)
    }

    /// Where its MUs enter and leave a conveyor, on the floor, with the way they head there.
    pub fn ends(&self) -> Option<((Point, f64), (Point, f64))> {
        let shape = self.shape.as_ref()?;
        let (first, last) = (shape.points.first()?, shape.points.last()?);
        let world = |point: &ShapePoint| (Point { x: self.centre.x + point.at.x, y: self.centre.y + point.at.y }, point.heading_degrees);
        Some((world(first), world(last)))
    }

    /// Where `count` MUs sit in the footprint: spread over a grid, in the order held, starting
    /// at the top left. One sits in the middle.
    /// How long and wide each place is when it holds `count` MUs, as `mu_spots` lays them out.
    pub fn mu_cell(&self, count: usize) -> (f64, f64) {
        let columns = (count as f64).sqrt().ceil().max(1.0) as usize;
        let rows = count.div_ceil(columns).max(1);
        (self.length / columns as f64, self.width / rows as f64)
    }

    pub fn mu_spots(&self, count: usize) -> Vec<Point> {
        let columns = (count as f64).sqrt().ceil().max(1.0) as usize;
        let rows = count.div_ceil(columns).max(1);
        let (step_x, step_y) = (self.length / columns as f64, self.width / rows as f64);
        (0..count)
            .map(|index| {
                let (column, row) = (index % columns, index / columns);
                self.local_to_world(Point {
                    x: (column as f64 + 0.5) * step_x - self.length / 2.0,
                    y: self.width / 2.0 - (row as f64 + 0.5) * step_y,
                })
            })
            .collect()
    }

    fn holds(&self, floor: Point) -> bool {
        if let Some(shape) = &self.shape {
            let local = Point { x: floor.x - self.centre.x, y: floor.y - self.centre.y };
            // Its band ends square at its start and end, as drawn, rather than round, so a click
            // on the object it meets there, such as a cross conveyor, finds that object.
            let last = shape.points.len().saturating_sub(2);
            return shape.points.windows(2).enumerate().any(|(index, pair)| {
                let (start, end) = (pair[0].at, pair[1].at);
                let (dx, dy) = (end.x - start.x, end.y - start.y);
                let along = (local.x - start.x) * dx + (local.y - start.y) * dy;
                let beyond = (index == 0 && along < 0.0) || (index == last && along > dx * dx + dy * dy);
                !beyond && distance_to_segment(local, start, end) <= shape.width / 2.0
            });
        }
        let local = rotate(Point { x: floor.x - self.centre.x, y: floor.y - self.centre.y }, -self.rotation_degrees);
        local.x.abs() <= self.length / 2.0 && local.y.abs() <= self.width / 2.0
    }

    /// Where a connection leaves the object: a conveyor's end, otherwise where a line towards
    /// `target` crosses its outline.
    fn leaving_towards(&self, target: Point) -> Point {
        if let Some((_, (end, _))) = self.ends() {
            return end;
        }
        self.edge_towards(target)
    }

    /// Where a connection arrives at the object: a conveyor's start, otherwise where a line from
    /// `source` crosses its outline.
    fn entering_from(&self, source: Point) -> Point {
        if let Some(((start, _), _)) = self.ends() {
            return start;
        }
        self.edge_towards(source)
    }

    /// Where a line from the centre towards `target` crosses the object's outline.
    fn edge_towards(&self, target: Point) -> Point {
        let along = Point { x: target.x - self.centre.x, y: target.y - self.centre.y };
        let local = rotate(along, -self.rotation_degrees);
        let reach = |half: f64, d: f64| if d == 0.0 { f64::INFINITY } else { half / d.abs() };
        let scale = reach(self.length / 2.0, local.x).min(reach(self.width / 2.0, local.y));
        if !scale.is_finite() {
            return self.centre;
        }
        Point { x: self.centre.x + along.x * scale, y: self.centre.y + along.y * scale }
    }

    /// An Indexing table's radius: the circle within its footprint.
    pub fn table_radius(&self) -> f64 {
        self.length.min(self.width) / 2.0
    }

    /// Where an Indexing table's place is, of `places`: on a circle inside its ring, place 1 at
    /// the left and the others following clockwise, turned with the table.
    pub fn place_spot(&self, place: u16, places: u16) -> Point {
        let radius = self.table_radius() - self.place_radius(places);
        let angle = (180.0 - f64::from(place) * 360.0 / f64::from(places.max(1))).to_radians();
        self.local_to_world(Point { x: radius * angle.cos(), y: radius * angle.sin() })
    }

    /// How big a place is drawn: as large as fits between its neighbours and inside the ring.
    pub fn place_radius(&self, places: u16) -> f64 {
        let outer = self.table_radius();
        let apart = std::f64::consts::PI / f64::from(places.max(2));
        (outer * apart.sin() / (1.0 + apart.sin())).min(outer / 3.0)
    }

    fn local_to_world(&self, local: Point) -> Point {
        let turned = rotate(local, self.rotation_degrees);
        Point { x: self.centre.x + turned.x, y: self.centre.y + turned.y }
    }

    /// The middle of a cross conveyor's side, on the floor.
    pub fn side_middle(&self, side: Side) -> Point {
        self.local_to_world(side_local(side, self.length, self.width))
    }

    /// How far it is across from `side` to the opposite side.
    fn across(&self, side: Side) -> f64 {
        if side.along_length() { self.length } else { self.width }
    }

    fn set_side(&mut self, side: Side, used: SideUse) {
        if let Some(sides) = self.sides.as_mut() {
            sides[side.index()] = used;
        }
    }
}

/// Where each connection starts and ends: at a cross conveyor's side's middle, at a conveyor's
/// end, or where the line between the two objects crosses an outline.
fn place_connections(objects: &[ObjectView], connections: &mut [Connection]) {
    for connection in connections {
        let (from, to) = (&objects[connection.from as usize], &objects[connection.to as usize]);
        let leaves = connection.from_side.map(|side| from.side_middle(side));
        let arrives = connection.to_side.map(|side| to.side_middle(side));
        connection.start = leaves.unwrap_or_else(|| from.leaving_towards(arrives.unwrap_or(to.centre)));
        connection.end = arrives.unwrap_or_else(|| to.entering_from(leaves.unwrap_or(from.centre)));
    }
}

/// How far outside its side a cross conveyor's exit is labelled, in metres.
const EXIT_LABEL_GAP: f64 = 0.35;

/// The middle of a side of a footprint `length` long and `width` wide, in its own frame.
fn side_local(side: Side, length: f64, width: f64) -> Point {
    match side {
        Side::Front => Point { x: length / 2.0, y: 0.0 },
        Side::Back => Point { x: -length / 2.0, y: 0.0 },
        Side::Left => Point { x: 0.0, y: width / 2.0 },
        Side::Right => Point { x: 0.0, y: -width / 2.0 },
    }
}

/// The way out through a side, counterclockwise from the object's own x axis.
fn side_heading(side: Side) -> f64 {
    match side {
        Side::Front => 0.0,
        Side::Left => 90.0,
        Side::Back => 180.0,
        Side::Right => 270.0,
    }
}

fn scaled(point: Point, by: f64) -> Point {
    Point { x: point.x * by, y: point.y * by }
}

fn distance(a: Point, b: Point) -> f64 {
    ((a.x - b.x).powi(2) + (a.y - b.y).powi(2)).sqrt()
}

fn rotate(point: Point, degrees: f64) -> Point {
    let (sin, cos) = degrees.to_radians().sin_cos();
    Point { x: point.x * cos - point.y * sin, y: point.x * sin + point.y * cos }
}

/// How big names under objects are drawn at this camera's zoom, in pixels, or `None` when they
/// would be too small to read.
pub fn label_size(camera: &Camera) -> Option<f64> {
    let size = LABEL_METRES * camera.pixels_per_metre;
    (size >= MIN_LABEL_PIXELS).then_some(size.min(MAX_LABEL_PIXELS))
}
