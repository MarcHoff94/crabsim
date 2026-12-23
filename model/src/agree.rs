//! Agreeing (ADR 0030, amended on 2026-11-28 after two agent trials): an agent proposes only
//! through requests, the user answers them, and the model's top-level expectations are exactly
//! what is agreed.
//!
//! A request holds its origin, the user's own words or the agent's own suggestion with its
//! reason, the agent that wrote it, its restatement and its draft lines, each new or replacing or
//! removing an agreed line, and a thread of the user's answers and of what each side changed
//! since. It waits until the user accepts it, its drafts then becoming agreed lines with the same
//! ids, or declines it, when it stays as the record of what was declined. Drafts of a waiting
//! request are judged in checks but count for no stage. What a check found, such as a request
//! being met, never goes into the model file: crabsim works it out from the checks it keeps, so
//! checking a model never changes it, and nor does it say whether a request is superseded, which
//! crabsim works out from the later requests.

use crate::expect::{CheckStage, Verdict};
use crate::{Expectation, Model, Problem};
use crabsim::time::format_time_exact;
use crabsim::SimTime;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Who a thread entry is by when it is the user's rather than an agent's.
pub const USER: &str = "user";

/// Where a request stands in the file: what the user answered.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RequestState {
    /// Not answered yet, or the user asked for changes: its drafts are judged, but no stage rests
    /// on them.
    #[default]
    Waiting,
    /// The user accepted it: its drafts are agreed lines, and it stays as their record.
    Accepted,
    /// The user declined it, saying why: it stays as the record, and isn't revised.
    Declined,
}

impl RequestState {
    pub const ALL: [RequestState; 3] = [RequestState::Waiting, RequestState::Accepted, RequestState::Declined];

    pub fn name(self) -> &'static str {
        match self {
            RequestState::Waiting => "waiting",
            RequestState::Accepted => "accepted",
            RequestState::Declined => "declined",
        }
    }

    pub fn named(name: &str) -> Option<RequestState> {
        RequestState::ALL.into_iter().find(|state| state.name() == name)
    }
}

/// What the user says to a request: the user's alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Answer {
    /// The whole request: its drafts become agreed lines, its replacements and removals apply.
    Accept,
    /// With a comment, which the agent works into the same request, which then waits again.
    AskForChanges,
    /// With a reason: it stays, declined.
    Decline,
}

impl Answer {
    pub const ALL: [Answer; 3] = [Answer::Accept, Answer::AskForChanges, Answer::Decline];

    pub fn name(self) -> &'static str {
        match self {
            Answer::Accept => "accept",
            Answer::AskForChanges => "ask_for_changes",
            Answer::Decline => "decline",
        }
    }

    pub fn named(name: &str) -> Option<Answer> {
        Answer::ALL.into_iter().find(|answer| answer.name() == name)
    }

    /// Asking for changes says which, and declining why.
    pub fn needs_comment(self) -> bool {
        self != Answer::Accept
    }
}

/// One entry of a request's thread: an answer of the user's, or a note of what someone changed
/// in the request since the conversation began, which crabsim writes.
#[derive(Debug, Clone, PartialEq)]
pub struct Said {
    /// When, in UTC, such as `2026-11-28T10:00:00Z`.
    pub at: String,
    /// `user`, or the agent by the name its harness gave, such as `claude-code`.
    pub by: String,
    /// The user's answer, or none for a note.
    pub answer: Option<Answer>,
    /// The user's comment or reason, or what a note says.
    pub comment: Option<String>,
}

impl Said {
    pub fn by_user(&self) -> bool {
        self.by == USER
    }
}

/// A line a request proposes: new, replacing an agreed line, or removing one.
#[derive(Debug, Clone, PartialEq)]
pub struct Draft {
    /// The line, written as an expectation is, or none for a removal. It becomes an agreed line
    /// with the same id when the request is accepted.
    pub line: Option<Expectation>,
    /// The agreed line it replaces, or with no line, removes.
    pub replaces: Option<String>,
}

impl Draft {
    /// A new line.
    pub fn new(line: Expectation) -> Draft {
        Draft { line: Some(line), replaces: None }
    }

    /// A line replacing the agreed line `id`.
    pub fn replacing(line: Expectation, id: impl Into<String>) -> Draft {
        Draft { line: Some(line), replaces: Some(id.into()) }
    }

    /// Removing the agreed line `id`.
    pub fn removing(id: impl Into<String>) -> Draft {
        Draft { line: None, replaces: Some(id.into()) }
    }

    /// Its line's id, or for a removal none.
    pub fn id(&self) -> Option<&str> {
        self.line.as_ref().map(|line| line.id.as_str())
    }

    /// The draft is known by its line's id, or a removal by the id it removes.
    pub fn named(&self, id: &str) -> bool {
        self.id() == Some(id) || (self.line.is_none() && self.replaces.as_deref() == Some(id))
    }
}

/// What a user or an agent wants from the model, with the draft lines that would check it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Request {
    /// Unique among the model's requests, with no spaces, such as `r1`.
    pub id: String,
    /// The user's own words, exactly, when the user asked for it.
    pub words: Option<String>,
    /// Why, when it is the agent's own suggestion rather than the user's words.
    pub reason: Option<String>,
    /// The agent that wrote it, by the name its harness gave, or none for the user's own or one
    /// from a file written before requests named their agent.
    pub agent: Option<String>,
    /// The agent's restatement in precise terms.
    pub restatement: Option<String>,
    /// The scenarios it proposes, in order (ADR 0043), which accepting it applies before its
    /// lines.
    pub scenarios: Vec<crate::ScenarioDraft>,
    /// The lines it proposes, in order.
    pub drafts: Vec<Draft>,
    /// The user's answers and the notes of what changed since, oldest first.
    pub thread: Vec<Said>,
    pub state: RequestState,
    /// What the request asks the user to publish as a version of a library, which accepting it
    /// does: a module of the agent's own model's code (spec issue 156, PR 3b-3), or the model's
    /// draft of the library (ADR 0040).
    pub publish: Option<Publish>,
    /// A library version the request asks the user to have the model use, adding it or moving
    /// to it from the version in use, which accepting the request does (ADR 0040, spec issue
    /// 339, PR A1).
    pub use_library: Option<UseLibrary>,
    /// A library the agent asks the right to edit, in its model's draft of it, for as long as
    /// it holds the model's claim, which accepting the request grants (ADR 0040, spec issue 339,
    /// PR A2).
    pub grant: Option<Grant>,
    /// Libraries the agent asks the user to import into crabsim, from a `.crablib` or a folder
    /// in the models folder, with its choice for each clash, which accepting the request does
    /// (ADR 0040, spec issue 339, PR A3).
    pub import_library: Option<ImportLibrary>,
}

// Publishing a version of a library that every model may name, frozen once accepted: a module
// of the model's own code as the library's code (spec issue 156, PR 3b-3), or without `module`
// the model's draft of the library (ADR 0040, spec issue 339, PR A2b). Plain comments, since its
// schema is in get_status's tool, whose size is budgeted.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, schemars::JsonSchema)]
pub struct Publish {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub module: Option<String>,
    pub library: String,
    pub version: u32,
}

// Using a library at a version (ADR 0040): added to the model's `libraries`, or upgraded to from
// the version it uses, its recorded moves rewriting the model. `versions` answers where versions
// of a library would then meet, by library: a version to use, or `"keep"` for every one (spec
// issue 339, PR A3). Plain comments, as `Publish`'s.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, schemars::JsonSchema)]
pub struct UseLibrary {
    pub library: String,
    pub version: u32,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub versions: BTreeMap<String, crate::MeetingChoice>,
}

impl UseLibrary {
    /// Using `library` at `version` with nothing answered where versions meet.
    pub fn new(library: impl Into<String>, version: u32) -> UseLibrary {
        UseLibrary { library: library.into(), version, versions: BTreeMap::new() }
    }

    /// Its `versions` as the answers using and upgrading take.
    pub fn answers(&self) -> Vec<crate::MeetingAnswer> {
        self.versions.iter().map(|(library, choice)| crate::MeetingAnswer { library: library.clone(), choice: *choice }).collect()
    }
}

// Importing the libraries of a `.crablib`, or of a folder, in the models folder into crabsim's
// home (ADR 0040, spec issue 339, PR A3), with a choice for each version installed already with
// other content. Plain comments, as `Publish`'s.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, schemars::JsonSchema)]
pub struct ImportLibrary {
    pub file: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub clashes: Vec<ClashChoice>,
}

// A version an import brings that is installed already with other content, and what to do.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ClashChoice {
    pub library: String,
    pub version: u32,
    pub choice: ClashAnswer,
}

// What to do where an imported version is installed already with other content (ADR 0040):
// install the imported one too, as the library's next free version, what it brings naming it
// there; install it in place of the installed one; or keep the installed one, and what the
// import brings uses it. Plain comments, as `Publish`'s, so the schema is a plain list of names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ClashAnswer {
    KeepBoth,
    Replace,
    UseExisting,
}

impl ClashAnswer {
    /// As a request's file writes it.
    pub fn name(self) -> &'static str {
        match self {
            ClashAnswer::KeepBoth => "keep_both",
            ClashAnswer::Replace => "replace",
            ClashAnswer::UseExisting => "use_existing",
        }
    }

    pub(crate) fn from_name(name: &str) -> Option<ClashAnswer> {
        [ClashAnswer::KeepBoth, ClashAnswer::Replace, ClashAnswer::UseExisting].into_iter().find(|answer| answer.name() == name)
    }
}

// The right to edit a library's draft for the model (ADR 0040), held with the agent's claim.
// Plain comments, as `Publish`'s.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, schemars::JsonSchema)]
pub struct Grant {
    pub library: String,
}

/// Whom a waiting request waits for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum WaitingFor {
    /// For the user's answer.
    User,
    /// For its agent to revise it, as the user asked.
    Agent,
}

/// Where a request stands, as crabsim reports it: what the file says, and once accepted, what
/// its lines' latest checks and the later requests say.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Standing {
    /// Not answered yet, or changes asked for.
    Waiting,
    /// Declined by the user.
    Declined,
    /// Accepted, and every line of it since replaced or removed by later requests.
    Superseded,
    /// Accepted, and every line of it met in its stage's latest check.
    Met,
    /// Accepted, and a line of it met in an earlier check but not in the latest.
    Broken,
    /// Accepted, and not every line of it met yet: unchecked, undecided, or never met.
    NotMetYet,
}

impl Request {
    /// The lines it proposes, removals left out.
    pub fn lines(&self) -> impl Iterator<Item = &Expectation> {
        self.drafts.iter().filter_map(|draft| draft.line.as_ref())
    }

    /// The agreed lines it replaces or removes, by id.
    pub fn takes_out(&self) -> impl Iterator<Item = &str> {
        self.drafts.iter().filter_map(|draft| draft.replaces.as_deref())
    }

    /// The draft known by `id`: a line's id, or a removal's.
    pub fn draft(&self, id: &str) -> Option<&Draft> {
        self.drafts.iter().find(|draft| draft.named(id))
    }

    /// Whom it waits for, while it waits: its agent after the user's latest word was to ask for
    /// changes, the user otherwise.
    pub fn waiting_for(&self) -> Option<WaitingFor> {
        if self.state != RequestState::Waiting {
            return None;
        }
        Some(match self.thread.last() {
            Some(said) if said.answer == Some(Answer::AskForChanges) => WaitingFor::Agent,
            _ => WaitingFor::User,
        })
    }

    /// What the user asked to change, while its agent hasn't revised it since.
    pub fn changes_asked(&self) -> Option<&str> {
        match self.waiting_for() {
            Some(WaitingFor::Agent) => self.thread.last().and_then(|said| said.comment.as_deref()),
            _ => None,
        }
    }

    /// Who may revise it now: its agent, or any agent if it names none, and only while it waits.
    pub fn revisable_by(&self, agent: &str) -> bool {
        self.state == RequestState::Waiting && self.agent.as_deref().is_none_or(|own| own == agent)
    }
}

impl Model {
    /// The request with this id.
    pub fn request(&self, id: &str) -> Option<&Request> {
        self.requests.iter().find(|request| request.id == id)
    }

    /// Every line crabsim judges: the agreed expectations, then the drafts of the requests still
    /// waiting, in file order. A line's place in this list is its index in a `Bound`, a check's
    /// groups and `settings_of`.
    pub fn lines(&self) -> Vec<Line<'_>> {
        let mut lines: Vec<Line<'_>> = self.expectations.iter().enumerate().map(|(index, expectation)| Line { place: LinePlace::Agreed(index), expectation }).collect();
        for (at, request) in self.requests.iter().enumerate().filter(|(_, request)| request.state == RequestState::Waiting) {
            for (place, draft) in request.drafts.iter().enumerate() {
                if let Some(line) = &draft.line {
                    lines.push(Line { place: LinePlace::Draft { request: at, draft: place }, expectation: line });
                }
            }
        }
        lines
    }

    /// The line at `index` in `lines`.
    pub fn line(&self, index: usize) -> &Expectation {
        if let Some(expectation) = self.expectations.get(index) {
            return expectation;
        }
        self.requests
            .iter()
            .filter(|request| request.state == RequestState::Waiting)
            .flat_map(|request| request.lines())
            .nth(index - self.expectations.len())
            .expect("a line's index")
    }

    /// Where the line at `index` is in the file, such as `/expectations/2` or
    /// `/requests/0/drafts/1`.
    pub fn line_pointer(&self, index: usize) -> String {
        if index < self.expectations.len() {
            return format!("/expectations/{index}");
        }
        self.lines().get(index).map(|line| line.place.pointer()).unwrap_or_default()
    }

    /// The waiting request the line at `index` is a draft of, or none for an agreed line.
    pub fn draft_of(&self, index: usize) -> Option<&Request> {
        match self.lines().get(index)?.place {
            LinePlace::Agreed(_) => None,
            LinePlace::Draft { request, .. } => self.requests.get(request),
        }
    }

    /// The agreed lines that came from the request `id`.
    pub fn lines_of(&self, id: &str) -> Vec<&Expectation> {
        self.expectations.iter().filter(|expectation| expectation.request.as_deref() == Some(id)).collect()
    }

    /// The accepted requests that replaced or removed a line of the request `id`.
    pub fn superseded_by(&self, id: &str) -> Vec<String> {
        let Some(request) = self.request(id) else { return Vec::new() };
        let own: Vec<&str> = request.lines().map(|line| line.id.as_str()).collect();
        self.requests
            .iter()
            .filter(|later| later.id != id && later.state == RequestState::Accepted && later.takes_out().any(|out| own.contains(&out)))
            .map(|later| later.id.clone())
            .collect()
    }

    /// Where the request `id` stands, given each line's verdict in its stage's latest check, if
    /// that judged it as it is, and whether an earlier check met it.
    pub fn standing(&self, id: &str, verdict: impl Fn(&Expectation) -> Option<Verdict>, met_before: impl Fn(&Expectation) -> bool) -> Standing {
        let Some(request) = self.request(id) else { return Standing::NotMetYet };
        match request.state {
            RequestState::Waiting => return Standing::Waiting,
            RequestState::Declined => return Standing::Declined,
            RequestState::Accepted => {}
        }
        let lines = self.lines_of(id);
        if lines.is_empty() && request.lines().next().is_some() {
            return Standing::Superseded;
        }
        let verdicts: Vec<(Option<Verdict>, &Expectation)> = lines.iter().map(|&line| (verdict(line), line)).collect();
        if verdicts.iter().all(|(verdict, _)| *verdict == Some(Verdict::Met)) {
            Standing::Met
        } else if verdicts.iter().any(|(verdict, line)| matches!(verdict, Some(Verdict::NotMet | Verdict::Error)) && met_before(line)) {
            Standing::Broken
        } else {
            Standing::NotMetYet
        }
    }

    /// The user's answer to the waiting request `id`, at the time `at`: accepting it makes its
    /// drafts agreed lines with the same ids, replacing or removing the lines they name, which
    /// is refused if one is no longer agreed.
    pub fn answer(&mut self, id: &str, answer: Answer, comment: Option<&str>, at: &str) -> Result<(), String> {
        let ids: Vec<&str> = self.requests.iter().map(|request| request.id.as_str()).collect();
        let Some(index) = self.requests.iter().position(|request| request.id == id) else {
            return Err(if ids.is_empty() { format!("there is no request `{id}`: the model has none") } else { format!("there is no request `{id}`: there are {}", ids.join(", ")) });
        };
        let comment = comment.map(str::trim).filter(|comment| !comment.is_empty());
        let request = &self.requests[index];
        if request.state != RequestState::Waiting {
            return Err(format!("`{id}` is {} already: only a waiting request is answered", request.state.name()));
        }
        match (answer, comment) {
            (Answer::AskForChanges, None) => return Err("say in `comment` what you want changed, which the agent then works into the request".into()),
            (Answer::Decline, None) => return Err("say in `comment` why you decline it, so no agent proposes it again without knowing".into()),
            _ => {}
        }
        if answer == Answer::Accept {
            for out in request.takes_out() {
                if !self.expectations.iter().any(|expectation| expectation.id == out) {
                    let by: Vec<String> = self.requests.iter().filter(|other| other.state == RequestState::Accepted && other.takes_out().any(|taken| taken == out)).map(|other| format!("`{}`", other.id)).collect();
                    let since = if by.is_empty() { String::new() } else { format!(": {} took it out", by.join(", ")) };
                    return Err(format!("`{id}` replaces or removes `{out}`, which is no longer agreed{since}. Ask for changes instead"));
                }
            }
            if let Some((_, message)) = self.scenarios_not_acceptable(request).into_iter().next() {
                return Err(format!("`{id}` can't be accepted: {message}. Ask for changes instead"));
            }
        }
        let request = self.requests[index].clone();
        if answer == Answer::Accept {
            self.accept_scenarios(index);
            for draft in &request.drafts {
                let at = draft.replaces.as_deref().and_then(|out| self.expectations.iter().position(|expectation| expectation.id == out));
                match (&draft.line, at) {
                    (Some(line), Some(at)) => self.expectations[at] = Expectation { request: Some(id.to_string()), ..line.clone() },
                    (Some(line), None) => self.expectations.push(Expectation { request: Some(id.to_string()), ..line.clone() }),
                    (None, Some(at)) => {
                        self.expectations.remove(at);
                    }
                    (None, None) => {}
                }
            }
        }
        let request = &mut self.requests[index];
        request.thread.push(Said { at: at.to_string(), by: USER.to_string(), answer: Some(answer), comment: comment.map(str::to_string) });
        request.state = match answer {
            Answer::Accept => RequestState::Accepted,
            Answer::AskForChanges => RequestState::Waiting,
            Answer::Decline => RequestState::Declined,
        };
        Ok(())
    }
}

/// A line crabsim judges, with where it is in the file.
#[derive(Debug, Clone, Copy)]
pub struct Line<'m> {
    pub place: LinePlace,
    pub expectation: &'m Expectation,
}

/// Where a line is in the file: among the agreed expectations, or a waiting request's drafts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinePlace {
    Agreed(usize),
    Draft { request: usize, draft: usize },
}

impl LinePlace {
    /// Its JSON Pointer.
    pub fn pointer(self) -> String {
        match self {
            LinePlace::Agreed(index) => format!("/expectations/{index}"),
            LinePlace::Draft { request, draft } => format!("/requests/{request}/drafts/{draft}"),
        }
    }
}

/// How long a check runs and how often, as a file gives it: each part left out takes the
/// stage's, and the stage's its default.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RunSettings {
    /// How long each observation runs after the warm-up.
    pub length: Option<SimTime>,
    /// Simulated time at the start of each observation that statistics leave out.
    pub warm_up: Option<SimTime>,
    /// How many observations.
    pub observations: Option<u32>,
}

impl RunSettings {
    pub fn is_empty(&self) -> bool {
        *self == RunSettings::default()
    }

    /// These settings, each part left out taken from `base`.
    pub fn over(&self, base: Settings) -> Settings {
        Settings {
            length: self.length.unwrap_or(base.length),
            warm_up: self.warm_up.unwrap_or(base.warm_up),
            observations: self.observations.unwrap_or(base.observations),
        }
    }
}

/// How a check runs, every part known.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, schemars::JsonSchema)]
pub struct Settings {
    #[serde(serialize_with = "written_time")]
    #[schemars(with = "String")]
    pub length: SimTime,
    #[serde(serialize_with = "written_time")]
    #[schemars(with = "String")]
    pub warm_up: SimTime,
    pub observations: u32,
}

fn written_time<S: serde::Serializer>(time: &SimTime, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(&format_time_exact(*time))
}

/// The most observations a check may have, as for any run.
pub const MAX_OBSERVATIONS: u32 = 10_000;

/// Each stage's run settings, as the model gives them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Stages {
    pub verification: RunSettings,
    pub validation: RunSettings,
}

impl Stages {
    pub fn is_empty(&self) -> bool {
        self.verification.is_empty() && self.validation.is_empty()
    }

    pub fn of(&self, stage: CheckStage) -> &RunSettings {
        match stage {
            CheckStage::Verification => &self.verification,
            CheckStage::Validation => &self.validation,
        }
    }

    pub fn of_mut(&mut self, stage: CheckStage) -> &mut RunSettings {
        match stage {
            CheckStage::Verification => &mut self.verification,
            CheckStage::Validation => &mut self.validation,
        }
    }

    /// A stage's settings: a day after no warm-up, one observation for verification, which is
    /// deterministic, and ten for validation.
    pub fn settings(&self, stage: CheckStage) -> Settings {
        let default = Settings { length: SimTime::from_secs(86_400), warm_up: SimTime::ZERO, observations: if stage == CheckStage::Verification { 1 } else { 10 } };
        self.of(stage).over(default)
    }
}

impl Model {
    /// The settings the line at `index` in `lines` is checked with: its own, over its stage's.
    pub fn settings_of(&self, index: usize) -> Settings {
        let line = self.line(index);
        line.run.over(self.stages.settings(line.stage))
    }

    /// The lines of a stage, agreed and drafts alike, by their place in `lines`, grouped by the
    /// settings they are checked with: one run for each group.
    pub fn checks_of(&self, stage: CheckStage) -> BTreeMap<Settings, Vec<usize>> {
        let mut groups: BTreeMap<Settings, Vec<usize>> = BTreeMap::new();
        for (index, line) in self.lines().iter().enumerate() {
            if line.expectation.stage == stage {
                groups.entry(self.settings_of(index)).or_default().push(index);
            }
        }
        groups
    }

    /// The problems in the model's requests, agreement and run settings.
    pub(crate) fn agreement_problems(&self) -> Vec<Problem> {
        let mut problems = Vec::new();
        let accepted: Vec<&str> = self.requests.iter().filter(|request| request.state == RequestState::Accepted).map(|request| request.id.as_str()).collect();
        for (index, expectation) in self.expectations.iter().enumerate() {
            let mut problem = |at: &str, message: String| problems.push(Problem { pointer: format!("/expectations/{index}{at}"), name: Some(expectation.id.clone()).filter(|id| !id.is_empty()), message });
            if let Some(request) = &expectation.request
                && !accepted.contains(&request.as_str())
            {
                problem("/request", format!("there is no accepted request `{request}`: an agreed line names the request it came from, or none for the user's own"));
            }
            run_problems(&expectation.run, &mut |at, message| problem(at, message));
        }
        for stage in [CheckStage::Verification, CheckStage::Validation] {
            run_problems(self.stages.of(stage), &mut |at, message| problems.push(Problem { pointer: format!("/stages/{}{at}", stage.name()), name: None, message }));
        }
        let agreed: Vec<&str> = self.expectations.iter().map(|expectation| expectation.id.as_str()).collect();
        let mut seen: BTreeMap<&str, usize> = BTreeMap::new();
        for (index, request) in self.requests.iter().enumerate() {
            let mut problem = |at: &str, message: String| problems.push(Problem { pointer: format!("/requests/{index}{at}"), name: Some(request.id.clone()).filter(|id| !id.is_empty()), message });
            if request.id.trim().is_empty() {
                problem("/id", "a request needs an id, such as `r1`".into());
            } else if request.id.contains(char::is_whitespace) {
                problem("/id", "a request's id has no spaces, such as `r1`".into());
            } else if let Some(first) = seen.get(request.id.as_str()) {
                problem("/id", format!("request {first} already has this id"));
            } else {
                seen.insert(&request.id, index);
            }
            let given = |text: &Option<String>| text.as_deref().is_some_and(|text| !text.trim().is_empty());
            match (given(&request.words), given(&request.reason)) {
                (true, true) => problem("/reason", "a request is the user's `words` or the agent's own suggestion with its `reason`, not both".into()),
                (false, false) => problem(
                    if request.words.is_some() { "/words" } else if request.reason.is_some() { "/reason" } else { "" },
                    "a request needs the user's own `words`, exactly, or for an agent's own suggestion its `reason`".into(),
                ),
                _ => {}
            }
            if request.agent.as_deref().is_some_and(|agent| agent.trim().is_empty()) {
                problem("/agent", "a request's `agent` names the agent that wrote it".into());
            }
            let waiting = request.state == RequestState::Waiting;
            let mut taken: Vec<&str> = Vec::new();
            for (place, draft) in request.drafts.iter().enumerate() {
                let at = format!("/drafts/{place}");
                if let Some(line) = &draft.line {
                    if !waiting && (line.id.trim().is_empty() || line.text.trim().is_empty()) {
                        problem(&at, "a draft line has its `id` and `text`".into());
                    }
                    if request.drafts[..place].iter().any(|earlier| earlier.id() == Some(line.id.as_str())) {
                        problem(&format!("{at}/id"), format!("`{}` is another draft of this request's id", line.id));
                    }
                    if waiting {
                        run_problems(&line.run, &mut |field, message| problem(&format!("{at}{field}"), message));
                    }
                }
                let Some(out) = draft.replaces.as_deref() else { continue };
                let field = if draft.line.is_some() { "replaces" } else { "removes" };
                if taken.contains(&out) {
                    problem(&format!("{at}/{field}"), format!("another draft of this request already replaces or removes `{out}`"));
                }
                taken.push(out);
                // Once answered, a request is a record: what it replaced may be gone.
                if waiting && !agreed.contains(&out) && !self.taken_out_by_accepted(out) {
                    let known = if agreed.is_empty() { "nothing is agreed yet".to_string() } else { format!("the agreed lines are {}", agreed.join(", ")) };
                    problem(&format!("{at}/{field}"), format!("there is no agreed line `{out}`: {known}"));
                }
            }
            for (place, said) in request.thread.iter().enumerate() {
                let at = format!("/thread/{place}");
                if said.at.trim().is_empty() {
                    problem(&format!("{at}/at"), "a thread entry says when, such as `2026-11-28T10:00:00Z`".into());
                }
                if said.by.trim().is_empty() {
                    problem(&format!("{at}/by"), format!("a thread entry says who: `{USER}` or the agent's name"));
                }
                let commented = said.comment.as_deref().is_some_and(|comment| !comment.trim().is_empty());
                match said.answer {
                    Some(_) if !said.by_user() => problem(&format!("{at}/by"), format!("only the user answers a request: an answer is by `{USER}`")),
                    Some(answer) if answer.needs_comment() && !commented => problem(&format!("{at}/comment"), format!("to {} says why in its `comment`", answer.name().replace('_', " "))),
                    None if !commented => problem(&format!("{at}/comment"), "a note says what changed in its `comment`".into()),
                    _ => {}
                }
            }
        }
        problems
    }

    /// Whether an accepted request replaced or removed the line `id`, which is then gone.
    fn taken_out_by_accepted(&self, id: &str) -> bool {
        self.requests.iter().any(|request| request.state == RequestState::Accepted && request.takes_out().any(|out| out == id))
    }

    /// Warnings about waiting requests: a draft replacing or removing a line an accepted request
    /// already took out, which can't be accepted until revised.
    pub(crate) fn request_warnings(&self) -> Vec<Problem> {
        let mut warnings = Vec::new();
        for (index, request) in self.requests.iter().enumerate().filter(|(_, request)| request.state == RequestState::Waiting) {
            for (at, message) in self.scenarios_not_acceptable(request) {
                warnings.push(Problem { pointer: format!("/requests/{index}{at}"), name: Some(request.id.clone()), message: format!("{message}: revise this request before the user can accept it") });
            }
            for (place, draft) in request.drafts.iter().enumerate() {
                let Some(out) = draft.replaces.as_deref() else { continue };
                if self.expectations.iter().any(|expectation| expectation.id == out) || !self.taken_out_by_accepted(out) {
                    continue;
                }
                let field = if draft.line.is_some() { "replaces" } else { "removes" };
                warnings.push(Problem {
                    pointer: format!("/requests/{index}/drafts/{place}/{field}"),
                    name: Some(request.id.clone()),
                    message: format!("`{out}` is no longer agreed, since another request replaced or removed it: revise this draft before the user can accept it"),
                });
            }
        }
        warnings
    }
}

pub(crate) fn run_problems(run: &RunSettings, problem: &mut dyn FnMut(&str, String)) {
    if run.length == Some(SimTime::ZERO) {
        problem("/length", "a check runs for longer than 0".into());
    }
    if let Some(observations) = run.observations
        && !(1..=MAX_OBSERVATIONS).contains(&observations)
    {
        problem("/observations", format!("a check has from 1 to {MAX_OBSERVATIONS} observations"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(id: &str) -> Expectation {
        Expectation::new(id, "model.mus_in since start >= 1")
    }

    /// An accepted `r1` with lines `e1` and `e2`, both agreed.
    fn agreed() -> Model {
        let mut model = Model::default();
        model.requests.push(Request { id: "r1".into(), words: Some("ship".into()), drafts: vec![Draft::new(line("e1")), Draft::new(line("e2"))], ..Request::default() });
        model.answer("r1", Answer::Accept, None, "2026-11-28T10:00:00Z").unwrap();
        model
    }

    #[test]
    fn accepting_makes_the_drafts_agreed_lines_naming_their_request() {
        let mut model = agreed();
        assert_eq!(model.expectations.iter().map(|line| (line.id.as_str(), line.request.as_deref())).collect::<Vec<_>>(), [("e1", Some("r1")), ("e2", Some("r1"))]);
        let request = &model.requests[0];
        assert_eq!(request.state, RequestState::Accepted);
        assert_eq!(request.drafts.len(), 2, "kept as the record");
        assert_eq!((request.thread[0].by.as_str(), request.thread[0].answer), (USER, Some(Answer::Accept)));
        assert!(model.answer("r1", Answer::Decline, Some("no"), "later").unwrap_err().contains("accepted already"));
    }

    #[test]
    fn a_request_is_met_broken_or_not_met_yet_from_its_lines_and_superseded_once_they_are_gone() {
        let mut model = agreed();
        let all = |verdict: Option<Verdict>| move |_: &Expectation| verdict;
        assert_eq!(model.standing("r1", all(Some(Verdict::Met)), |_| false), Standing::Met);
        assert_eq!(model.standing("r1", all(None), |_| true), Standing::NotMetYet, "not checked");
        assert_eq!(model.standing("r1", all(Some(Verdict::NotMet)), |_| false), Standing::NotMetYet, "never met");
        assert_eq!(model.standing("r1", all(Some(Verdict::NotMet)), |_| true), Standing::Broken, "met before");
        assert_eq!(model.standing("r1", |line: &Expectation| if line.id == "e1" { Some(Verdict::Met) } else { Some(Verdict::Undecided) }, |_| true), Standing::NotMetYet);
        // A later request replaces e1 and removes e2.
        model.requests.push(Request { id: "r2".into(), reason: Some("stricter".into()), drafts: vec![Draft::replacing(line("e3"), "e1"), Draft::removing("e2")], ..Request::default() });
        assert_eq!(model.standing("r2", all(None), |_| false), Standing::Waiting);
        assert_eq!(model.lines().len(), 3, "e1, e2 and the draft e3");
        model.answer("r2", Answer::Accept, None, "later").unwrap();
        assert_eq!(model.expectations.iter().map(|line| line.id.as_str()).collect::<Vec<_>>(), ["e3"], "replaced in its place, the other removed");
        assert_eq!(model.standing("r1", all(Some(Verdict::Met)), |_| true), Standing::Superseded);
        assert_eq!(model.superseded_by("r1"), ["r2"]);
        assert_eq!(model.standing("r2", all(Some(Verdict::Met)), |_| false), Standing::Met);
    }

    #[test]
    fn asking_for_changes_and_declining_say_why_and_a_request_waits_for_its_agent_then() {
        let mut model = Model::default();
        model.requests.push(Request { id: "r1".into(), words: Some("ship".into()), agent: Some("claude-code".into()), drafts: vec![Draft::new(line("e1"))], ..Request::default() });
        assert_eq!(model.requests[0].waiting_for(), Some(WaitingFor::User));
        assert!(model.answer("r1", Answer::AskForChanges, Some("  "), "t").is_err(), "a comment is needed");
        model.answer("r1", Answer::AskForChanges, Some("two a minute"), "t").unwrap();
        let request = &model.requests[0];
        assert_eq!((request.state, request.waiting_for(), request.changes_asked()), (RequestState::Waiting, Some(WaitingFor::Agent), Some("two a minute")));
        assert!(model.expectations.is_empty());
        assert!(request.revisable_by("claude-code") && !request.revisable_by("another"));
        assert!(model.answer("r1", Answer::Decline, None, "t").is_err(), "a reason is needed");
        model.answer("r1", Answer::Decline, Some("not now"), "t").unwrap();
        assert_eq!(model.requests[0].state, RequestState::Declined);
        assert!(!model.requests[0].revisable_by("claude-code"));
        assert_eq!(model.standing("r1", |_| None, |_| false), Standing::Declined);
        assert!(model.lines().is_empty(), "a declined request's drafts aren't judged");
    }

    #[test]
    fn accepting_a_request_whose_line_is_gone_is_refused() {
        let mut model = agreed();
        for id in ["r2", "r3"] {
            model.requests.push(Request { id: id.into(), reason: Some("drop it".into()), drafts: vec![Draft::removing("e1")], ..Request::default() });
        }
        model.answer("r2", Answer::Accept, None, "t").unwrap();
        let refused = model.answer("r3", Answer::Accept, None, "t").unwrap_err();
        assert!(refused.contains("`e1`, which is no longer agreed: `r2` took it out"), "{refused}");
        assert_eq!(model.requests[2].state, RequestState::Waiting, "nothing changed");
    }

    #[test]
    fn settings_come_from_the_expectation_then_its_stage_then_the_default() {
        let mut stages = Stages::default();
        assert_eq!(stages.settings(CheckStage::Verification), Settings { length: SimTime::from_secs(86_400), warm_up: SimTime::ZERO, observations: 1 });
        assert_eq!(stages.settings(CheckStage::Validation).observations, 10);
        stages.validation.length = Some(SimTime::from_secs(3600));
        let own = RunSettings { observations: Some(30), ..RunSettings::default() };
        assert_eq!(own.over(stages.settings(CheckStage::Validation)), Settings { length: SimTime::from_secs(3600), warm_up: SimTime::ZERO, observations: 30 });
    }
}
