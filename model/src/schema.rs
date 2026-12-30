//! The published JSON Schema of a model file, generated from the types below. They mirror the
//! file's shape for `schemars`, while `read.rs` reads files by hand so it can report every problem
//! at once. Tests keep the two from drifting apart: every file the reader accepts must pass the
//! schema, the attributes must match, and the committed schema file must be the one generated here.
//!
//! The schema checks a file's shape, so an editor can point out mistakes as they are typed. The
//! reader's checks go further: names that must exist, classes going round in a circle, seconds
//! below 60, a Source that would create MUs forever. The operation catalogue can reuse these types
//! for its own input schemas, so the two never disagree.

use schemars::JsonSchema;
use serde_json::Value;

/// A time: a number with its unit, s, min, h or d, such as "300s", "5min", "1.5h" or "2d"; a bare
/// number of seconds, such as "300"; or as crabsim's UI shows time: minutes and seconds, or hours,
/// minutes and seconds, with days in front and a fraction of a second at the end, such as "1:30",
/// "8:00:00", "2d 06:00:00" or "0:00:12.5". crabsim saves it as the UI shows it, "300s" as
/// "00:05:00".
#[derive(JsonSchema)]
#[schemars(extend("pattern" = r"^\s*((\d+\.?\d*|\.\d+)\s*(s|min|h|d)|\d+\s*d(\s*((\d+:)?\d+:)?\d+(\.\d+)?)?|((\d+:)?\d+:)?\d+(\.\d+)?)\s*$"))]
pub struct Time(pub String);

/// An instance's name: not empty, no spaces at either end, and holding neither `/`, which joins
/// folders and names in a class's path, nor `@`, kept for a library's kept version (ADR 0040).
#[derive(JsonSchema)]
#[schemars(extend("pattern" = r"^[^/@\s]([^/@]*[^/@\s])?$"))]
pub struct PlacedName(pub String);

/// A class's or folder's path (ADR 0040): its folders and its own name joined by `/`, such as
/// `Welding/Robot cell`, each part a name with no spaces at either end, and none holding `@`.
#[derive(JsonSchema)]
#[schemars(extend("pattern" = r"^[^/@\s]([^/@]*[^/@\s])?(/[^/@\s]([^/@]*[^/@\s])?)*$"))]
pub struct Path(pub String);

/// A crabsim model file. It holds the model only: a run's seed, length and warm-up are not part
/// of it.
#[derive(JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(title = "crabsim model file")]
pub struct ModelFile {
    /// Where this schema is, for editors. crabsim ignores it, keeps it when saving, and never
    /// needs the file it names to exist.
    #[serde(rename = "$schema")]
    pub schema: Option<String>,
    /// The format's version, 5. Versions 2 to 4 are still read, and saved as version 5 on their
    /// next change: version 4 wrote shares as numbers and types in lower case, version 3 had stages
    /// rather than scenarios, and in version 2 expectations each had a `state` and requests listed
    /// them. Version 1, with each instance's `successors` instead of a list of connections, isn't
    /// read any more.
    #[schemars(extend("enum" = [5, 4, 3, 2]))]
    pub format_version: u64,
    /// What the model is, as a whole.
    pub description: Option<String>,
    /// The layout the model stands in, a file of its own in `layouts/` (ADR 0046): it changes no
    /// result.
    pub layout: Option<LayoutUseFile>,
    /// The user's own enums (ADR 0044), each with its words: `{"Colour": ["red", "blue"]}`. Its
    /// name is then a type, as an MU attribute's `type`. A library's enum is named
    /// `conveyors/Colour`.
    #[schemars(extend("propertyNames" = { "pattern": r"^[A-Za-z][A-Za-z0-9_]*$" }))]
    pub enums: Option<std::collections::BTreeMap<String, EnumFile>>,
    /// The model's own classes, in any order. Each derives from a built-in class (Source,
    /// Station, Buffer, Drain, Conveyor, or MU for an MU class) or from another class here.
    pub classes: Option<Vec<ClassFile>>,
    /// Folders the model keeps that no class's path names, such as a new folder still empty, each
    /// a path (ADR 0040). The folders classes' paths name need no entry.
    pub folders: Option<Vec<Path>>,
    /// The material-flow objects, in the order a run initialises them.
    pub instances: Vec<InstanceFile>,
    /// The ways MUs pass from one instance to another, in any order: each says its own place in
    /// both orders it belongs to, so sorting the list changes nothing.
    pub connections: Option<Vec<ConnectionFile>>,
    /// The model's hooks around crabsim's own Init and Reset, each running user code (ADR 0029).
    pub hooks: Option<ModelHooksFile>,
    /// The libraries the model uses, each with the version it uses, such as `{"robots": 2}`
    /// (ADR 0040): their classes are named `robots/<path>`, and hooks call `robots.<function>`.
    /// Where two versions of a library meet, an entry says which: `{"version": 4, "kept": [3]}`
    /// keeps version 3 beside 4, its classes named `conveyors@3/<path>`, and `{"version": 2,
    /// "uses": {"conveyors": 4}}` has the library, and every library it brings, use version 4 in
    /// place of the one they pin. A library and a module of the model's own code can't share a
    /// name.
    pub libraries: Option<std::collections::BTreeMap<String, LibraryUse>>,
    /// From a file of version 3 or older, checked in stages, which become scenarios. Not written
    /// again.
    #[schemars(extend("deprecated" = true))]
    pub stages: Option<StagesFile>,
    /// The conditions the model is checked under (ADR 0043), in the order people see them. Each
    /// expectation names the scenarios it counts in.
    pub scenarios: Option<Vec<ScenarioFile>>,
    /// Written by crabsim in the model a run in a scenario keeps, and not needed in any other: the
    /// texts the scenario took from attributes of the user's own, by the attribute's name, so that
    /// lines comparing with one still read.
    pub texts_replaced: Option<std::collections::BTreeMap<String, Vec<String>>>,
    /// What the user or an agent wants from the model, each with its draft lines and the user's
    /// answers (ADR 0030): the only way an agent proposes a line.
    pub requests: Option<Vec<RequestFile>>,
    /// What the model must achieve, as agreed: checks crabsim judges on its own after a run (ADR
    /// 0030), the user's own and those of accepted requests.
    pub expectations: Option<Vec<ExpectationFile>>,
}

/// An enum's words, at least one, each once, with no spaces at either end.
#[derive(JsonSchema)]
#[schemars(extend("minItems" = 1, "uniqueItems" = true))]
pub struct EnumFile(pub Vec<EnumWord>);

#[derive(JsonSchema)]
#[schemars(extend("pattern" = r"^[^\s,]([^,]*[^\s,])?$"))]
pub struct EnumWord(pub String);

/// A length above 0: a number of metres, or text with its unit, m, cm, mm or km, such as
/// "600 mm". Saved as a number of metres.
#[derive(JsonSchema)]
#[serde(untagged)]
pub enum Metres {
    Number(#[schemars(extend("exclusiveMinimum" = 0))] f64),
    WithUnit(LengthText),
}

/// A length, 0 or more, written as any length.
#[derive(JsonSchema)]
#[serde(untagged)]
pub enum MetresFromZero {
    Number(#[schemars(range(min = 0))] f64),
    WithUnit(LengthText),
}

/// A distance, which may be below 0, written as any length.
#[derive(JsonSchema)]
#[serde(untagged)]
pub enum AnyMetres {
    Number(f64),
    WithUnit(#[schemars(extend("pattern" = r"^\s*[-+]?(\d+\.?\d*|\.\d+)\s*(m|cm|mm|km)?\s*$"))] String),
}

#[derive(JsonSchema)]
#[schemars(extend("pattern" = r"^\s*\+?(\d+\.?\d*|\.\d+)\s*(m|cm|mm|km)?\s*$"))]
pub struct LengthText(pub String);

/// A speed above 0: a number of metres a second, or text with its unit, m/s, cm/s, mm/s, m/min or
/// km/h, such as "30 m/min". Saved as a number of metres a second.
#[derive(JsonSchema)]
#[serde(untagged)]
pub enum MetresASecond {
    Number(#[schemars(extend("exclusiveMinimum" = 0))] f64),
    WithUnit(#[schemars(extend("pattern" = r"^\s*\+?(\d+\.?\d*|\.\d+)\s*(m/s|cm/s|mm/s|m/min|km/h)?\s*$"))] String),
}

/// An angle: a number of degrees, or text with its unit, ° or deg, such as "90°". Saved as a
/// number of degrees.
#[derive(JsonSchema)]
#[serde(untagged)]
pub enum Degrees {
    Number(f64),
    WithUnit(#[schemars(extend("pattern" = r"^\s*[-+]?(\d+\.?\d*|\.\d+)\s*(°|deg)?\s*$"))] String),
}

/// An angle above 0 and below 90 degrees, written as any angle.
#[derive(JsonSchema)]
#[serde(untagged)]
pub enum InclineFile {
    Number(#[schemars(extend("exclusiveMinimum" = 0, "exclusiveMaximum" = 90))] f64),
    WithUnit(#[schemars(extend("pattern" = r"^\s*\+?0*(\d{1,2}(\.\d*)?|\.\d+)\s*(°|deg)?\s*$"))] String),
}

/// A share of time above 0% and below 100%, such as "95%". A number, 0.95, as versions before 5
/// wrote it, is read too.
#[derive(JsonSchema)]
#[serde(untagged)]
pub enum AvailabilityFile {
    Percent(#[schemars(extend("pattern" = r"^\s*\+?0*(\d{1,2}(\.\d*)?|\.\d+)\s*%\s*$"))] String),
    Number(#[schemars(extend("exclusiveMinimum" = 0, "exclusiveMaximum" = 1))] f64),
}

/// A share of an MU's length from 0% to 100%, such as "50%". A number, 0.5, as versions before 5
/// wrote it, is read too.
#[derive(JsonSchema)]
#[serde(untagged)]
pub enum BookingPointFile {
    Percent(#[schemars(extend("pattern" = r"^\s*\+?0*(100(\.0*)?|\d{1,2}(\.\d*)?|\.\d+)\s*%\s*$"))] String),
    Number(#[schemars(range(min = 0, max = 1))] f64),
}

/// A scenario (ADR 0043): the conditions a model is checked under, the model itself staying as it
/// is.
#[derive(JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ScenarioFile {
    /// Unique among the model's scenarios, such as `A bad month`: expectations name it.
    #[schemars(extend("pattern" = r"^\S(.*\S)?$"))]
    pub name: String,
    /// How long each run is after the warm-up, such as "20d". A day by default.
    pub length: Option<Time>,
    /// Simulated time at the start of each run that statistics leave out. None by default.
    pub warm_up: Option<Time>,
    /// How many runs, from 1 to 10,000. By default 10, or 1 where nothing is random, as with all
    /// breakdowns off.
    #[schemars(range(min = 1, max = 10_000))]
    pub observations: Option<u32>,
    /// Whether it runs by itself when the window opens the model, when an agent releases it and
    /// before an experiment, each time only if its last check isn't current. By default only
    /// where nothing is random.
    pub runs_by_itself: Option<bool>,
    /// The values that differ from the model's. Applied in order, each row to what the rows
    /// before it left.
    pub changes: Option<Vec<ChangedValueFile>>,
}

/// A row of a scenario: which objects have which attribute at which value there, such as every
/// Production station but M05 at 94% availability.
#[derive(JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ChangedValueFile {
    /// Every object that has the attribute, without `objects` and `classes`.
    pub all: Option<bool>,
    /// Objects, by name.
    pub objects: Option<Vec<String>>,
    /// Classes of objects, each reaching every object of it or of a class derived from it, also
    /// one with a value of its own.
    pub classes: Option<Vec<String>>,
    /// The objects left out again.
    pub except: Option<ExceptFile>,
    /// What it changes.
    pub attribute: ChangeableFile,
    /// For `breakdowns`, `availability` and `repair_time`, the failure profile meant. All of an
    /// object's by default.
    pub profile: Option<String>,
    /// A fixed value, as the attribute is written in the model, a share as "94%"; or for a time,
    /// `speed` or `gap` one relative to each object's own, with its sign, such as "-10%".
    pub value: NewValueFile,
}

/// The objects a row leaves out: by name, and every one of a class.
#[derive(JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ExceptFile {
    pub objects: Option<Vec<String>>,
    pub classes: Option<Vec<String>>,
}

/// What a row of a scenario can change: one of crabsim's own attributes, or one a class of objects
/// declares in `own_attributes`.
#[derive(JsonSchema)]
#[serde(untagged)]
pub enum ChangeableFile {
    BuiltIn(BuiltInChangeableFile),
    Own(OwnChangeableFile),
}

/// An attribute of the user's own that a class of objects declares, by its name, but for a table or
/// list.
#[derive(JsonSchema)]
pub struct OwnChangeableFile(#[schemars(regex(pattern = r"^[A-Za-z][A-Za-z0-9_]*$"), extend("not" = never_own()))] pub String);

/// The names crabsim keeps, which no class of objects declares.
fn never_own() -> serde_json::Value {
    use crabsim::figures::Figure;
    let built_in = crate::Attribute::ALL.into_iter().map(crate::Attribute::name).chain(Figure::ALL.into_iter().map(Figure::name));
    let mut names: Vec<&str> = built_in.chain(crate::carrying::RESERVED).chain(crate::State::ALL.into_iter().map(crate::State::name)).chain([crate::observe::STATE, crate::observe::MUS, "forced_failure", crate::carrying::OLDER_NAME]).collect();
    names.extend(crate::Changeable::ALL.iter().filter(|changeable| changeable.about_breakdowns()).map(crate::Changeable::name));
    names.sort_unstable();
    names.dedup();
    serde_json::json!({ "enum": names })
}

/// What a row can change in every model.
#[derive(JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum BuiltInChangeableFile {
    /// "off": the objects never break down.
    Breakdowns,
    /// Their failure profiles' availability, such as "94%", never relative.
    Availability,
    /// Their failure profiles' mean repair time, the distribution keeping its shape.
    RepairTime,
    Interval,
    /// A Station's time for every MU; relative, its own time and that of each of its lines.
    ProcessTime,
    LoadTime,
    UnloadTime,
    IndexTime,
    DwellingTime,
    SwitchTime,
    ReleaseTime,
    TurnTime,
    Speed,
    Gap,
    /// A whole number, or for a Buffer "unlimited".
    Capacity,
    StartingMus,
    /// The MU class a Source makes, by name, in place of what it had: another one, or its `orders`,
    /// after which its `limit` counts again.
    MuClass,
    Limit,
    /// The order list a Source works off, by name, in place of what it had: its `mu_class` and
    /// `limit`, or another list.
    Orders,
    Accumulating,
    StopFreezesDwelling,
    /// Where MUs go first after a Station: an object, or a class standing for its objects.
    Detour,
}

/// A row's value: a text such as "off", "94%", "45s", "-10%", "unlimited" or the name of an object or
/// an MU class, a number, or true or false.
#[derive(JsonSchema)]
#[serde(untagged)]
pub enum NewValueFile {
    Text(String),
    Number(f64),
    YesNo(bool),
}

/// A scenario a request proposes, or a removal of one of the model's.
#[derive(JsonSchema)]
#[serde(untagged)]
pub enum ScenarioDraftFile {
    Scenario(ProposedScenarioFile),
    Removal(ScenarioRemovalFile),
}

/// A proposed scenario, written as a scenario is.
#[derive(JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProposedScenarioFile {
    #[schemars(extend("pattern" = r"^\S(.*\S)?$"))]
    pub name: String,
    pub length: Option<Time>,
    pub warm_up: Option<Time>,
    #[schemars(range(min = 1, max = 10_000))]
    pub observations: Option<u32>,
    pub runs_by_itself: Option<bool>,
    pub changes: Option<Vec<ChangedValueFile>>,
    /// The scenario it takes the place of when the request is accepted. With another `name`, the
    /// expectations that count in it follow.
    pub replaces: Option<String>,
}

/// A scenario to remove when the request is accepted. Not while an expectation counts in it alone.
#[derive(JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ScenarioRemovalFile {
    /// The scenario's name.
    pub removes: String,
}

/// Each stage's run settings, in a file older than scenarios.
#[derive(JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StagesFile {
    pub verification: Option<RunSettingsFile>,
    pub validation: Option<RunSettingsFile>,
}

/// How a stage's checks run, each part left out taking its default.
#[derive(JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RunSettingsFile {
    /// How long each observation runs after the warm-up, such as "1d" or "8:00:00".
    pub length: Option<Time>,
    /// Simulated time at the start of each observation that statistics leave out.
    pub warm_up: Option<Time>,
    /// How many observations, from 1 to 10,000.
    #[schemars(range(min = 1, max = 10_000))]
    pub observations: Option<u32>,
}

/// A request's use_library entry (ADR 0040): a library at a version for the model to use.
#[derive(JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UseLibraryFile {
    /// The library's name.
    #[schemars(extend("pattern" = r"^[a-z][a-z0-9_]*$"))]
    pub library: String,
    /// The version to use.
    #[schemars(range(min = 1))]
    pub version: u32,
    /// Where versions of a library would then meet, which to use, by library name: a version,
    /// or `"keep"` for every one, a kept version's classes named `<library>@<version>/<path>`.
    #[schemars(extend("propertyNames" = { "pattern": r"^[a-z][a-z0-9_]*$" }))]
    pub versions: Option<std::collections::BTreeMap<String, crate::MeetingChoice>>,
}

/// A request's grant entry (ADR 0040): a library the agent asks the right to edit in the model's
/// draft of it, while it holds the model's claim.
#[derive(JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GrantFile {
    /// The library's name.
    #[schemars(extend("pattern" = r"^[a-z][a-z0-9_]*$"))]
    pub library: String,
}

/// A request's discard_library_draft entry (ADR 0040): the library whose draft, made for
/// this model, the agent asks the user to throw away.
#[derive(JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DiscardLibraryDraftFile {
    /// The library's name.
    #[schemars(extend("pattern" = r"^[a-z][a-z0-9_]*$"))]
    pub library: String,
}

/// A request's import_library entry (ADR 0040).
#[derive(JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ImportLibraryFile {
    /// The `.crablib`, or a folder, beside the crabsim file, by its path from there.
    pub file: String,
    /// For each version the import brings that is installed already with other content, what to
    /// do, one choice for each.
    pub clashes: Option<Vec<ClashChoiceFile>>,
}

/// A version an import brings that is installed already with other content, and what to do.
#[derive(JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ClashChoiceFile {
    /// The library's name.
    #[schemars(extend("pattern" = r"^[a-z][a-z0-9_]*$"))]
    pub library: String,
    /// The version the import brings.
    #[schemars(range(min = 1))]
    pub version: u32,
    pub choice: ClashAnswerFile,
}

/// What to do with an imported version installed already with other content.
#[derive(JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ClashAnswerFile {
    /// Install the imported one too, as the library's next free version, what the import brings
    /// naming it there.
    KeepBoth,
    /// Install the imported one in place of the installed one.
    Replace,
    /// Keep the installed one, and what the import brings uses it.
    UseExisting,
}

/// A request's publish entry: a module of the model's own code (spec issue 156), or without
/// `module` the model's draft of the library (ADR 0040), to publish as the library's version.
#[derive(JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PublishFile {
    /// The module, in the model's own code folder; left out to publish the model's draft of the
    /// library (ADR 0040).
    pub module: Option<String>,
    /// The library whose draft in this model becomes a new library, `library`, of its own
    /// (ADR 0049), always at version 1. Never with `module`.
    #[schemars(extend("pattern" = r"^[a-z][a-z0-9_]*$"))]
    pub from: Option<String>,
    /// The library's name.
    #[schemars(extend("pattern" = r"^[a-z][a-z0-9_]*$"))]
    pub library: String,
    /// The version it becomes: 1 for a new library, else the next.
    #[schemars(range(min = 1))]
    pub version: u32,
}

/// A library's version a model uses, a whole number from 1.
#[derive(JsonSchema)]
#[schemars(transparent)]
pub struct LibraryVersion(#[schemars(range(min = 1))] pub u32);

/// How a model uses a library: the version alone, or with the choices made where two versions
/// of a library meet (ADR 0040).
#[derive(JsonSchema)]
#[serde(untagged)]
pub enum LibraryUse {
    /// The version the model uses.
    Version(LibraryVersion),
    /// The version with the choices made where versions meet.
    Choices(LibraryChoices),
}

/// A library's version the model uses with the choices made where two versions of a library
/// meet.
#[derive(JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LibraryChoices {
    /// The version the model uses, whose classes are named `<library>/<path>`.
    pub version: LibraryVersion,
    /// Versions kept beside it, each a separate set of classes named `<library>@<version>/<path>`
    /// and a code module `<library>@<version>`.
    pub kept: Option<Vec<LibraryVersion>>,
    /// The versions this library, and every library it brings, uses in place of those they pin,
    /// such as `{"conveyors": 4}`.
    pub uses: Option<std::collections::BTreeMap<String, LibraryVersion>>,
}

/// A library's or code module's name: lowercase letters, digits and `_`, starting with a letter,
/// at most 64 characters.
#[derive(JsonSchema)]
#[schemars(extend("pattern" = r"^[a-z][a-z0-9_]{0,63}$"))]
pub struct LibraryName(pub String);

/// The layout a model stands in, and where the layout lies in the model.
#[derive(JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LayoutUseFile {
    /// The layout's name: its file is `layouts/<name>.json` in the project.
    #[schemars(extend("pattern" = r#"^[^\s/\\:*?"<>|\x00-\x1f]([^/\\:*?"<>|\x00-\x1f]*[^\s./\\:*?"<>|\x00-\x1f])?$"#))]
    pub name: String,
    /// Where the layout's zero lies in the model, in metres. The model's zero if left out.
    pub position: Option<PointFile>,
    /// How far the layout is turned about its zero, counter-clockwise. 0 if left out.
    pub rotation_degrees: Option<Degrees>,
}

/// A point seen from above, in metres.
#[derive(JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PointFile {
    pub x: AnyMetres,
    pub y: AnyMetres,
}

/// A point of a drawing, in its own coordinates and unit, as the CAD program shows it.
#[derive(JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DrawingPointFile {
    pub x: f64,
    pub y: f64,
}

/// A crabsim layout file, `layouts/<name>.json` (ADR 0046): where a line has to fit, which models
/// name in their `layout`. Several models can stand in one, and it changes no result.
#[derive(JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(title = "crabsim layout file")]
pub struct LayoutFile {
    /// Where this schema is, so an editor checks the file as it's typed. crabsim ignores it.
    #[serde(rename = "$schema")]
    pub schema: Option<String>,
    /// The layout file format's version, 1. It also tells a layout from a model.
    #[schemars(extend("enum" = [1]))]
    pub layout_version: u64,
    /// What the layout is of.
    pub description: Option<String>,
    /// The CAD files shown under the models that stand in the layout, the first drawn lowest.
    pub drawings: Option<Vec<DrawingFile>>,
    /// What the models that stand in the layout are checked against: an object that doesn't fit
    /// gets a warning, and still runs.
    pub hall: Option<HallFile>,
}

/// The hall: its outline, pillars, areas kept clear and the distance to keep, each left out when
/// it isn't known. Lengths are in metres, points `[x, y]` in the layout's own coordinates.
#[derive(JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HallFile {
    /// The corners of the inside of its walls in order, either way round, such as
    /// `[[0, 0], [72, 0], [72, 48], [0, 48]]`.
    pub outline: Option<OutlineFile>,
    /// How high the walls are, for a view. Nothing is checked against it.
    pub wall_height: Option<Metres>,
    /// Its pillars, a grid or one an entry.
    pub pillars: Option<Vec<PillarsFile>>,
    /// The areas where no object may stand, such as an aisle.
    pub keep_clear: Option<Vec<KeepClearFile>>,
    /// The distance objects keep from the walls and the pillars. 0 if left out.
    pub clearance: Option<MetresFromZero>,
}

/// The corners of the hall. An empty list says nothing of it.
#[derive(JsonSchema)]
#[schemars(extend("maxItems" = 1001))]
pub struct OutlineFile(pub Vec<PairFile>);

/// Two lengths, along x and along y, such as `[12, 24]`.
#[derive(JsonSchema)]
pub struct PairFile(pub [AnyMetres; 2]);

/// Two lengths above 0, along x and along y, such as `[0.5, 0.5]`.
#[derive(JsonSchema)]
pub struct SizeFile(pub [Metres; 2]);

/// Two lengths, 0 or more, along x and along y.
#[derive(JsonSchema)]
pub struct StepFile(pub [MetresFromZero; 2]);

/// Pillars of one size: one, with its place in `at`, or a grid, with `every`, `from` and `to`.
#[derive(JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(extend("oneOf" = [
    { "required": ["at"], "properties": { "every": false, "from": false, "to": false } },
    { "required": ["every", "from", "to"], "properties": { "at": false } }
]))]
pub struct PillarsFile {
    /// How thick a pillar is along x and y, such as `[0.5, 0.5]`. A specification often leaves it
    /// out: ask for it, or write in the layout's `description` what is assumed.
    pub size: SizeFile,
    /// Where the middle of a single pillar is.
    pub at: Option<PairFile>,
    /// How far apart the pillars of a grid are, from middle to middle, along x and along y.
    pub every: Option<StepFile>,
    /// The middle of a grid's first pillar, the one with the smallest x and y.
    pub from: Option<PairFile>,
    /// The middle of its last, the one with the largest x and y. Its x or y is that of `from`
    /// where there is a single row.
    pub to: Option<PairFile>,
    /// How high the pillars are. Up to the roof if left out.
    pub height: Option<Metres>,
}

/// An area where no object may stand.
#[derive(JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct KeepClearFile {
    /// What it is, such as `Aisle`. Each has its own.
    #[schemars(extend("pattern" = r"\S"))]
    pub name: String,
    /// Its corners in order, either way round.
    #[schemars(extend("minItems" = 3, "maxItems" = 1001))]
    pub area: Vec<PairFile>,
    /// How far up it is kept clear, so that a conveyor can cross above. All the way if left out.
    pub up_to: Option<Metres>,
}

/// A drawing, a CAD file shown at its real size. crabsim checks nothing against it.
#[derive(JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DrawingFile {
    /// The DXF file's name in `layouts/drawings/`, such as `hall 3.dxf`. A layout shows a file
    /// once.
    #[schemars(extend("pattern" = r#"^[^\s/\\:*?"<>|\x00-\x1f][^/\\:*?"<>|\x00-\x1f]*\.[dD][xX][fF]$"#))]
    pub file: String,
    /// The unit the drawing's coordinates are in. Left out, it is the one the DXF names, so give
    /// it only where the DXF names none or a wrong one.
    #[schemars(extend("enum" = ["mm", "cm", "dm", "m", "km", "in", "ft"]))]
    pub unit: Option<String>,
    /// The scale it is drawn at, such as `1:100`, where 1 on the drawing is 100 in the hall. `1:1`
    /// if left out, as CAD drawings nearly always are.
    #[schemars(extend("pattern" = r"^\s*(\d+\.?\d*|\.\d+)\s*:\s*(\d+\.?\d*|\.\d+)\s*$"))]
    pub scale: Option<String>,
    /// The point of the drawing that lies at `position` and that it turns about, in the drawing's
    /// own coordinates and unit: for a site plan far from its zero, its lower left corner. Its
    /// zero if left out.
    pub base_point: Option<DrawingPointFile>,
    /// Where the base point lies in the layout, in metres. The layout's zero if left out.
    pub position: Option<PointFile>,
    /// How far the drawing is turned about its base point, counter-clockwise. 0 if left out.
    pub rotation_degrees: Option<Degrees>,
    /// How strongly it is drawn, from 0% to 100%, such as "40%". 100% if left out.
    pub strength: Option<StrengthFile>,
    /// The layers switched off, by their names in the DXF.
    pub layers_off: Option<Vec<LayerName>>,
}

/// A share from 0% to 100%, such as "40%". A number, 0.4, is read too.
#[derive(JsonSchema)]
#[serde(untagged)]
pub enum StrengthFile {
    Percent(#[schemars(extend("pattern" = r"^\s*\+?0*(100(\.0*)?|\d{1,2}(\.\d*)?|\.\d+)\s*%\s*$"))] String),
    Number(#[schemars(range(min = 0, max = 1))] f64),
}

#[derive(JsonSchema)]
#[schemars(extend("minLength" = 1))]
pub struct LayerName(pub String);

/// A crabsim library file, `library.json` (ADR 0040): a named, versioned tree of folders holding
/// classes, MU classes and code modules, which models use at a pinned version.
#[derive(JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(title = "crabsim library file")]
pub struct LibraryFile {
    /// Where this schema is, so an editor checks the file as it's typed. crabsim ignores it.
    #[serde(rename = "$schema")]
    pub schema: Option<String>,
    /// The library file format's version, 2. Version 1, which wrote shares and types as a model
    /// file of version 4 does, is still read.
    #[schemars(extend("enum" = [2, 1]))]
    pub format_version: u64,
    /// The library's name, which a model names it by and puts before its classes' paths, such as
    /// `conveyors/Pallet`.
    pub name: LibraryName,
    /// Its version, a whole number from 1, frozen once published.
    #[schemars(range(min = 1))]
    pub version: u32,
    /// What tells the library from another of the same name, given by crabsim and the same in every
    /// version. A library published before ids has none.
    #[schemars(extend("pattern" = r"^[0-9a-f]{32}$"))]
    pub id: Option<String>,
    /// What the library is for.
    pub description: Option<String>,
    /// The crabsim version that published it.
    pub crabsim: Option<String>,
    /// The libraries it builds on, each with the version it uses, such as `{"conveyors": 3}`. Its
    /// classes derive from theirs by path, `conveyors/Pallet`.
    pub libraries: Option<std::collections::BTreeMap<String, LibraryVersion>>,
    /// The enums it defines, which a model using it names as its classes, `conveyors/Colour`.
    #[schemars(extend("propertyNames" = { "pattern": r"^[A-Za-z][A-Za-z0-9_]*$" }))]
    pub enums: Option<std::collections::BTreeMap<String, EnumFile>>,
    /// Folders it keeps that no class's path names, each a path.
    pub folders: Option<Vec<Path>>,
    /// Its classes and MU classes, in exactly the form of a model file's, each named by its path
    /// in the library. A library never refines a built-in class.
    pub classes: Option<Vec<ClassFile>>,
    /// Its code modules, whose sources and built modules sit beside the file.
    pub code: Option<Vec<LibraryName>>,
    /// The classes moved or renamed since the version before, so upgrading a model rewrites the
    /// lines naming them.
    pub moves: Option<Vec<MoveFile>>,
}

/// A class moved to another folder or renamed since a library's version before.
#[derive(JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MoveFile {
    /// Its path in the version before.
    pub from: Path,
    /// Its path in this version.
    pub to: Path,
}

/// A request (ADR 0030): what the user or an agent wants from the model, with the draft lines
/// that would check it, which become agreed expectations only once the user accepts it.
#[derive(JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RequestFile {
    /// Unique among the model's requests, with no spaces, such as `r1`.
    #[schemars(extend("pattern" = r"^\S+$"))]
    pub id: String,
    /// The user's own words, exactly, when the user asked for it. A request has these or, for an
    /// agent's own suggestion, its `reason`.
    pub words: Option<String>,
    /// Why, when it is an agent's own suggestion rather than the user's words.
    pub reason: Option<String>,
    /// The agent that wrote it, by the name its harness gave, such as `claude-code`: only it
    /// revises the request. Left out for the user's own.
    pub agent: Option<String>,
    /// The agent's restatement in precise terms.
    pub restatement: Option<String>,
    /// The scenarios it proposes (ADR 0043): each new, taking the place of the one it names in
    /// `replaces`, or removing one, `removes` alone. Accepting the request applies them before
    /// its lines, which may count in them.
    pub scenarios: Option<Vec<ScenarioDraftFile>>,
    /// The lines it proposes: each new, replacing an agreed line it names in `replaces`, or
    /// removing one, `removes` alone. Accepted, they become agreed expectations with the same ids,
    /// and stay here as the record.
    pub drafts: Option<Vec<DraftFile>>,
    /// The user's answers, and notes of what changed since the conversation began, oldest first.
    pub thread: Option<Vec<SaidFile>>,
    /// `waiting`, the default, `accepted` or `declined`, which only the user answers. Whether it
    /// is met, broken or superseded is what crabsim's checks and later requests say, never
    /// written here. An older file's `open` and `built` are read as waiting, or accepted with
    /// `accepted`.
    pub state: Option<RequestStateFile>,
    /// What to publish as a version of a library, which accepting the request does: a module of
    /// the agent's own model's code, or without `module` the model's draft of the library, frozen
    /// in `libraries/<library>/v<version>/`; publishing the draft moves the model to that version.
    pub publish: Option<PublishFile>,
    /// A library version the request asks the model to use (ADR 0040), which accepting the
    /// request does: added to `libraries`, or upgraded to from the version in use, the moves it
    /// recorded rewriting the model's lines.
    pub use_library: Option<UseLibraryFile>,
    /// A library the agent asks the right to edit, in the model's draft of it, while it holds
    /// the model's claim, which accepting the request grants.
    pub grant: Option<GrantFile>,
    /// Libraries to import into crabsim from a `.crablib` or a folder beside the crabsim file, which
    /// accepting the request does, with a choice for each version installed already with other
    /// content.
    pub import_library: Option<ImportLibraryFile>,
    /// The library whose draft, made for this model, the agent asks the user to throw away, which
    /// accepting the request does: the model goes back to the version the draft started from.
    pub discard_library_draft: Option<DiscardLibraryDraftFile>,
    /// From an older file: the ids of the expectations that checked it. Read and converted into
    /// drafts, and not written again.
    #[schemars(extend("deprecated" = true))]
    pub expectations: Option<Vec<String>>,
    /// From an older file: the user accepted it. Read and converted, and not written again.
    #[schemars(extend("deprecated" = true))]
    pub accepted: Option<bool>,
}

#[derive(JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RequestStateFile {
    Waiting,
    Accepted,
    Declined,
    /// From an older file.
    Open,
    /// From an older file.
    Built,
}

/// A line a request proposes, or a removal of an agreed line.
#[derive(JsonSchema)]
#[serde(untagged)]
pub enum DraftFile {
    Line(DraftLineFile),
    Removal(RemovalFile),
}

/// A draft line, written as an expectation is.
#[derive(JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DraftLineFile {
    /// Its id, which it keeps once agreed: unique among the agreed expectations and the drafts of
    /// waiting requests.
    #[schemars(extend("pattern" = r"^\S+$"))]
    pub id: String,
    /// The check as one line, as an expectation's `text`.
    pub text: String,
    /// The scenarios it is to count in, by name, at least one: the model's or its request's own. A
    /// layout rule counts in none.
    pub scenarios: Option<Vec<String>>,
    /// From before scenarios, as are `length`, `warm_up` and `observations`: only a request
    /// answered then still has them, as its record.
    #[schemars(extend("deprecated" = true))]
    pub stage: Option<StageFile>,
    pub assumptions: Option<String>,
    pub source: Option<String>,
    #[schemars(extend("deprecated" = true))]
    pub length: Option<Time>,
    #[schemars(extend("deprecated" = true))]
    pub warm_up: Option<Time>,
    #[schemars(extend("deprecated" = true))]
    #[schemars(range(min = 1, max = 10_000))]
    pub observations: Option<u32>,
    /// The agreed expectation it replaces when the request is accepted.
    pub replaces: Option<String>,
}

/// A draft that removes an agreed expectation when the request is accepted.
#[derive(JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RemovalFile {
    /// The agreed expectation's id.
    pub removes: String,
}

/// One entry of a request's thread.
#[derive(JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SaidFile {
    /// When, in UTC, such as `2026-11-28T10:00:00Z`.
    pub at: String,
    /// `user`, or the agent by its name.
    pub by: String,
    /// The user's answer: `accept`, `ask_for_changes` or `decline`. Left out for a note.
    pub answer: Option<AnswerFile>,
    /// The user's comment, required to ask for changes, or reason, required to decline; or what a
    /// note says.
    pub comment: Option<String>,
}

#[derive(JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AnswerFile {
    Accept,
    AskForChanges,
    Decline,
}

#[derive(JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AgreementFile {
    Proposed,
    Accepted,
    Questioned,
}

/// An expectation: a check of the model crabsim judges on its own.
#[derive(JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ExpectationFile {
    /// Unique among the model's expectations, with no spaces, such as `presses-busy`.
    #[schemars(extend("pattern" = r"^\S+$"))]
    pub id: String,
    /// The check as one line: `[every|mean] <instance, class or model>.<figure> <now|since start|
    /// last <time>|always> <comparison> <value>`, such as `every Press.working_share since
    /// start >= 60%`, `Buffer X.mus always <= 20` or `model.throughput_per_hour last 8h >= 400/h`. A
    /// reference figure, measured on the real line, is `=` with a tolerance after `±`: in the
    /// figure's unit, or a percentage of the value for a figure not in shares, such as
    /// `Drain.throughput_per_hour since start = 4100/d ± 3%`. A line about each MU entering an
    /// object has no scope word: `[every] <instance or class>.entering_mu.<class, step or
    /// lead_time_s> <comparison> <value>`, such as `Weld 1.entering_mu.class = Frame`, `Press.
    /// entering_mu.class in Frame, Door` or `Shipping.entering_mu.lead_time_s <= 1h`. An
    /// object's own attribute is read `now`, as the run ends, such as `Weld 1.tool_wear now <= 80%`
    /// (ADR 0044). A layout rule is about the model itself, judged without a run (ADR 0046):
    /// `model.<floor_space_m2, floor_length_m, floor_width_m, cross_conveyors, curves, overlaps,
    /// collisions or out_of_place> <comparison> <value>` or `<MU class>.<length or width>
    /// <comparison> <value>`, such as `model.curves = 0` or `Pallet.length = 1.8 m`. The figures of a run are the results store's, which list_figures gives with their units and scopes, and the
    /// operation syntax gives each form with examples.
    pub text: String,
    /// The scenarios it counts in, by name, at least one, with a verdict for each. A layout rule
    /// counts in none and leaves them out.
    pub scenarios: Option<Vec<String>>,
    /// From an older file, as are `length`, `warm_up` and `observations`, which its scenarios
    /// have now. Not written again.
    #[schemars(extend("deprecated" = true))]
    pub stage: Option<StageFile>,
    /// What it takes for granted, such as "two shifts a day".
    pub assumptions: Option<String>,
    /// Where it comes from: a SysML element, a document or a person; for a reference figure, where
    /// it was measured, such as the line's MES for October.
    pub source: Option<String>,
    /// The accepted request it came from, or left out for the user's own.
    pub request: Option<String>,
    /// From an older file, where every line was here: `proposed`, read into a request's drafts,
    /// or `accepted` or `questioned`, read as agreed. Not written again.
    #[schemars(extend("deprecated" = true))]
    pub state: Option<AgreementFile>,
    /// From an older file: why an agent questioned it. Dropped as the line is agreed again.
    #[schemars(extend("deprecated" = true))]
    pub question: Option<String>,
    #[schemars(extend("deprecated" = true))]
    pub length: Option<Time>,
    #[schemars(extend("deprecated" = true))]
    pub warm_up: Option<Time>,
    #[schemars(extend("deprecated" = true))]
    #[schemars(range(min = 1, max = 10_000))]
    pub observations: Option<u32>,
}

#[derive(JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StageFile {
    Verification,
    Validation,
}

/// The model's hooks: before Init, with objects in their default state and nothing queued; after
/// Init, every object's Init done; before Reset, which may only read and log; and after Reset,
/// objects back in their default state and the code's memory fresh.
#[derive(JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ModelHooksFile {
    pub before_init: Option<LifecycleHookFile>,
    pub after_init: Option<LifecycleHookFile>,
    pub before_reset: Option<LifecycleHookFile>,
    pub after_reset: Option<LifecycleHookFile>,
}

#[derive(JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LifecycleHookFile {
    pub code: CodeCallFile,
}

/// A call of user code: a module's function and its parameters' values.
#[derive(JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CodeCallFile {
    /// `<module>.<function>`, the module being `code/<module>.wasm` in the project.
    #[schemars(regex(pattern = r"^[A-Za-z0-9_-]+\.[A-Za-z0-9_]+$"))]
    pub function: String,
    /// Each parameter's value by name, as the function declares them: a number, true or false, a
    /// time as text such as "300s" or "1:30", or an instance's name.
    pub with: Option<serde_json::Map<String, serde_json::Value>>,
}

/// A hook on entry or on exit: user code run at each trigger point it names.
#[derive(JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CodeHookFile {
    pub code: CodeCallFile,
    /// Where along the MU it runs, each once: its front, its booking point or its rear. The
    /// booking point alone by default.
    #[schemars(length(min = 1))]
    pub at: Option<Vec<TriggerPointFile>>,
}

/// One row of an observer (ADR 0038 amended): the function called at every change of its
/// attribute, given the old and new value, or "off" to switch off a class's row on it.
#[derive(JsonSchema)]
#[serde(untagged)]
pub enum ObserverRowFile {
    Call(CodeCallFile),
    Off(OffFile),
}

/// Switches off the row a class above has on this attribute.
#[derive(JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum OffFile {
    Off,
}

#[derive(JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TriggerPointFile {
    Front,
    BookingPoint,
    Rear,
}

/// A distribution user code chooses: one successor, which the MU then waits for alone, hold, or
/// its default strategy.
#[derive(JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CodeDistributionFile {
    pub code: CodeCallFile,
    /// The strategy that chooses when the code answers default. Round robin when left out.
    pub default: Option<CodeDefaultFile>,
    /// Asks the code as the MU comes in, at this trigger point, rather than when it wants to
    /// leave, at the user's own risk. Not for a CrossConveyor.
    pub asked_on_entry: Option<TriggerPointFile>,
}

/// Round robin, weighted or by destination.
#[derive(JsonSchema)]
#[serde(untagged)]
pub enum CodeDefaultFile {
    RoundRobin(RoundRobinFile),
    Weighted(WeightedFile),
    ByDestination(ByDestinationFile),
}

/// A connection from one instance to another. Moving along it takes no time.
#[derive(JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ConnectionFile {
    /// The instance MUs leave, which can't be a Drain.
    pub from: String,
    /// The instance MUs enter, which can't be a Source or `from` itself.
    pub to: String,
    /// Its place among the connections out of `from`, the order MUs are offered round-robin:
    /// 1 to n with no gaps or repeats.
    #[schemars(range(min = 1))]
    pub exit: u64,
    /// Its place among the connections into `to`, 1 to n with no gaps or repeats. Nothing reads
    /// it yet, so it doesn't change results until an entrance rule does.
    #[schemars(range(min = 1))]
    pub entrance: u64,
    /// What the connection is, such as "via the lift".
    pub description: Option<String>,
    /// The side of `from` it leaves by: given when `from` is a cross conveyor, and only then. A
    /// side is an entry side or an exit side, never both, and has one connection.
    pub from_side: Option<SideFile>,
    /// The side of `to` it comes in by: given when `to` is a cross conveyor, and only then.
    pub to_side: Option<SideFile>,
}

/// One of a cross conveyor's four sides: front, where its own x axis points, back, left, 90°
/// counter-clockwise from the front, and right.
#[derive(JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SideFile {
    Front,
    Back,
    Left,
    Right,
}

/// A cross conveyor's exit sides, each with the destinations it takes: instances, or classes
/// standing for any of their instances.
#[derive(JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ExitsFile {
    pub front: Option<Vec<String>>,
    pub back: Option<Vec<String>>,
    pub left: Option<Vec<String>>,
    pub right: Option<Vec<String>>,
}

/// A class of the model's own, or, named like a built-in class and with no parent, this model's
/// own values for that built-in class, which every class and instance built on it inherits.
#[derive(JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ClassFile {
    /// Unique among classes, and its path (ADR 0040): its folders and its own name joined by `/`,
    /// such as `Welding/Robot cell`. A built-in class's bare name at the root, such as `Station`,
    /// makes it this model's own values for that built-in class.
    pub name: Path,
    /// The class it derives from: Source, Station, Buffer, Drain, Conveyor, MU or another class in
    /// the file.
    /// Left out only on a class named like a built-in class, and required on every other.
    pub parent: Option<String>,
    /// Only the values this class changes from its parent.
    pub attributes: Option<AttributesFile>,
}

/// One material-flow object.
#[derive(JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InstanceFile {
    /// Unique among instances, holding neither `/` nor `@`.
    pub name: PlacedName,
    /// Source, Station, Buffer, Drain, Conveyor or a class in the file derived from one: not an MU
    /// class.
    pub class: String,
    /// Its stream: with a run's seed, it gives the instance's random numbers, so runs of two
    /// variants with the same seed draw the same numbers for it. Unique in the model. crabsim
    /// gives one when the instance is placed: changing it ends pairing with every earlier run.
    pub stream: Option<u64>,
    /// The centre of its footprint, in metres. Visual only.
    pub position: Option<PositionFile>,
    /// Only the values set on this instance. Anything else comes from its class.
    pub attributes: Option<AttributesFile>,
}

/// A position in metres.
#[derive(JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PositionFile {
    pub x: AnyMetres,
    pub y: AnyMetres,
    /// Height above the floor, 0 if left out.
    pub z: Option<AnyMetres>,
}

/// The values a class or instance sets. Each applies to some built-in classes only, and anything
/// left out is inherited. Any other name is an attribute of the user's own that a class declares in
/// `own_attributes` (ADR 0044), with its value here, such as `"tool_wear": "5%"`.
#[derive(JsonSchema)]
pub struct AttributesFile {
    /// Source: the time between creating an MU and offering it on. 0 by default, which creates
    /// the next MU as soon as one leaves.
    pub interval: Option<Time>,
    /// Station: the time it works on each MU, or a time by MU, as when/then lines or by a code
    /// function, with the Station's own time as `default`. 0 by default, a dummy Station that takes no time.
    pub process_time: Option<ProcessTimeFile>,
    /// Any object: random failures. Left out, it never fails.
    pub failures: Option<FailuresValue>,
    /// Station, Buffer: how many MUs it holds from the start of a run, at most its capacity, in
    /// the order they count as having entered. 0 by default.
    pub starting_mus: Option<u64>,
    /// Station, Buffer: how many MUs it holds. A Station's is a whole number from 1 to 10,000, and
    /// 1 by default: one machine working on that many MUs at once. A Buffer's is unlimited by
    /// default. MU class: as a carrier, how many MUs each of its MUs carries, `{"x": 2, "y": 2,
    /// "z": 1}` places along each axis (ADR 0036). x·y·z MUs; the axes only arrange the drawing.
    /// Left out, its MUs carry nothing.
    pub capacity: Option<CapacityFile>,
    /// Station: when it begins work on its MUs. Individual by default. AssemblyStation:
    /// `all_parts`, its work beginning once every part is on the main MU, or `each_part`, each
    /// part worked as it is loaded. all_parts by default.
    pub start: Option<StartFile>,
    /// Source: how many MUs it makes in a run before it stops, such as the carriers of a loop. No
    /// limit by default.
    pub limit: Option<u64>,
    /// Source: the order list it works off, an `Order list` by its name, in place of `mu_class` and
    /// `limit`. Its rows are worked off in order, each from its `Start` or once the one before is done,
    /// making `Count` MUs of the class `Product`, one an `interval`. After the last the Source stops,
    /// and goes on if code adds an order.
    pub orders: Option<String>,
    /// Source: whether it begins its order list again after the last order. False by default.
    pub repeat_orders: Option<bool>,
    /// A class: the attributes of the user's own its objects, or an MU class's MUs, have beside
    /// crabsim's (ADR 0044), by name, each with its type and the value it starts with, such as
    /// `{"tool_wear": {"type": "Share", "default": "0%"}, "order": {"type": "Int"}}`. A derived class
    /// has its parents' and its own. A derived class or an instance gives one another starting value
    /// by its name among its attributes. A name has one type in the whole model.
    pub own_attributes: Option<std::collections::BTreeMap<String, OwnAttributeFile>>,
    /// From an older file: what an MU class's `own_attributes` were called. Not written again.
    #[schemars(extend("deprecated" = true))]
    pub mu_attributes: Option<std::collections::BTreeMap<String, OwnAttributeFile>>,
    /// AssemblyStation: the main MU, which the parts are loaded onto and which leaves carrying
    /// them, by entrance or by MU class (ADR 0036).
    pub main: Option<ChooseFile>,
    /// AssemblyStation: the parts loaded onto each main MU, each entry by entrance or by MU class,
    /// with how many, in order. Parts wait in front until the main MU is in.
    #[schemars(length(min = 1))]
    pub parts: Option<Vec<PartFile>>,
    /// AssemblyStation with start all_parts: `station`, its own process time once all parts are
    /// on, or `sum`, that and each part entry's process time for each of its parts. station by
    /// default.
    pub parts_time: Option<PartsTimeFile>,
    /// DisassemblyStation: what it takes off each MU it works on and the exit each leaves by
    /// (ADR 0036), in order. Parts leave first, the carrier last, by an exit no entry names.
    #[schemars(length(min = 1))]
    pub unload: Option<Vec<UnloadFile>>,
    /// Station of capacity 1: how long it takes to load each MU it takes in, before its work. 0
    /// by default.
    pub load_time: Option<Time>,
    /// Station of capacity 1: how long it takes to unload each finished MU once a successor takes
    /// it, the successor receiving it meanwhile. 0 by default.
    pub unload_time: Option<Time>,
    /// IndexingTable: its places, from place 1, moving on together at each index, each with its
    /// own process time. Four places of 0 s by default.
    #[schemars(length(min = 1, max = 65535))]
    pub places: Option<Vec<TablePlaceFile>>,
    /// IndexingTable: the place it loads MUs at, counted from 1. 1 by default.
    #[schemars(range(min = 1, max = 65535))]
    pub load_place: Option<u16>,
    /// IndexingTable: the place it unloads MUs at, counted from 1, which may be the load place. The
    /// last by default.
    #[schemars(range(min = 1, max = 65535))]
    pub unload_place: Option<u16>,
    /// IndexingTable: how long it takes to move its places on together. 2 s by default.
    pub index_time: Option<Time>,
    /// Buffer: how long each MU stays before it may leave, counted from its own entry. 0 by
    /// default.
    pub dwelling_time: Option<Time>,
    /// Buffer: which of the MUs whose dwelling time is over it passes on next. First in, first
    /// out by default.
    pub exit_strategy: Option<ExitStrategyFile>,
    /// Buffer: how many MUs each of its fill histogram's 64 bars covers, from 1. Left out, it is
    /// automatic: one each, doubling whenever more MUs come than the bars reach. Set, the last bar
    /// collects everything beyond, such as 315 or more with a width of 5.
    #[schemars(range(min = 1))]
    pub histogram_bar_width: Option<u64>,
    /// Buffer: whether an interruption freezes the dwelling time of the MUs dwelling in it, so they
    /// become ready later by its length. False by default: their dwelling time runs on.
    pub stop_freezes_dwelling: Option<bool>,
    /// Any object: its size in metres and rotation in degrees. Visual only.
    pub dimensions: Option<DimensionsFile>,
    /// Any object: free text saying what it is. Visual only.
    pub description: Option<String>,
    /// Any object: the model's own note on what a state means for it, by state, shown beside
    /// crabsim's definition of the state. Only states its built-in class can be in, each note not
    /// empty. Inherited as a whole. Visual only.
    pub state_notes: Option<StateNotesFile>,
    /// Source, Station, Buffer, Conveyor: which successor receives the MU it passes on (ADR 0016).
    /// Round robin by default. Inherited as a whole.
    pub distribution: Option<DistributionFile>,
    /// Source: the MU class whose MUs it makes, `MU` or a class derived from it. `MU` by default.
    pub mu_class: Option<String>,
    /// Source: its own values for the MUs it makes, changing its MU class's. Inherited as a whole.
    pub mu_values: Option<MuValuesFile>,
    /// MU class: its footprint's length along the way it travels, in metres. 0.6 by default.
    /// CrossConveyor: its length along its own x axis, from its back to its front, 0.6 by default.
    pub length: Option<Metres>,
    /// MU class: its footprint's width across the way it travels, in metres, 0.4 by default.
    /// Conveyor: how wide it is, in metres, 0.6 by default: an MU wider than this doesn't fit.
    /// CrossConveyor: its width from its right side to its left, 0.6 by default.
    pub width: Option<Metres>,
    /// MU class: where its booking point is, as a share of its length from its front, 0% at the
    /// front and 100% at the rear. Where it is decides when it passes from one object to the next.
    /// 50% by default, its centre.
    pub booking_point: Option<BookingPointFile>,
    /// Conveyor: the line its MUs follow (ADR 0024), as segments from its position, heading along
    /// its rotation, each starting where the one before ends. Lengths are in plan, and the
    /// conveyor's length counts each in 3D, rise included. One straight of 5 m by default.
    #[schemars(length(min = 1))]
    pub path: Option<Vec<SegmentFile>>,
    /// Conveyor, CrossConveyor: how fast it moves its MUs, in metres per second, above 0. 0.5 by
    /// default.
    pub speed: Option<MetresASecond>,
    /// Conveyor: the least space between two MUs on it, in metres, 0 or more. 0 by default.
    pub gap: Option<MetresFromZero>,
    /// Conveyor: whether MUs behind a stopped one close up and stop while the rest still move,
    /// true by default, or every MU stops as a whole when the first can't leave and they all start
    /// again together.
    pub accumulating: Option<bool>,
    /// Conveyor: which way its MUs travel along its path, "forward", from its first segment to its
    /// last, the default, or "backward". Its start, where MUs enter, is then the path's last point.
    pub direction: Option<DirectionFile>,
    /// Conveyor: the tightest bend its path may have, as a radius in metres. Unset by default:
    /// then only half its width, inside which its inner edge would fold.
    pub min_radius: Option<Metres>,
    /// Conveyor: the steepest its path may climb or fall, in degrees. 30 by default.
    pub max_incline: Option<InclineFile>,
    /// MU class: the steps its MUs follow (ADR 0026), each a destination and an optional process
    /// time. An MU entering a Station its next step names is worked on for the step's time, or
    /// the Station's own without one, and moves on to its next step. None by default. Inherited
    /// as a whole.
    pub work_plan: Option<Vec<WorkStepFile>>,
    /// Station: where every MU it works on goes before carrying on with its plan, such as Rework:
    /// an instance, or a class standing for any of its instances (ADR 0025). None by default.
    pub detour: Option<String>,
    /// CrossConveyor: how long an MU turning there stands at its centre, such as a lift raising
    /// it onto cross rollers. 2 s by default.
    pub switch_time: Option<Time>,
    /// CrossConveyor: how long it takes no MU after one that turned has left, such as its lift
    /// going back down. 0 by default.
    pub release_time: Option<Time>,
    /// CrossConveyor: each exit side's destinations. An MU whose next destination one of them
    /// stands for leaves by that side, turning at the centre, unless the side straight across
    /// takes it too; every other MU goes straight through. None by default. Inherited as a whole.
    pub exits: Option<ExitsFile>,
    /// CrossConveyor: the exit sides that turn an MU that would leave by them crosswise, so it
    /// leaves lengthwise, after any switch. None by default. Inherited as a whole.
    #[schemars(extend("uniqueItems" = true))]
    pub turns: Option<Vec<SideFile>>,
    /// CrossConveyor: how long turning an MU takes. 2 s by default.
    pub turn_time: Option<Time>,
    /// Any type: user code run as an MU comes in (ADR 0029). None by default. Inherited as a
    /// whole.
    pub on_entry: Option<CodeHookFile>,
    /// Any type but Drain: user code run as an MU leaves, after it has moved on. None by
    /// default. Inherited as a whole.
    pub on_exit: Option<CodeHookFile>,
    /// Any type and MU classes: an observer (ADR 0038 amended), a table from each attribute it
    /// observes to the function called at every change of it with the old and new value, such as
    /// {"failed": {"function": "lines.down_or_up", "with": {}}}. An object observes `state`, each
    /// state as yes/no (`failed`, `blocked`, ...), `mus` and a Station's `process_time`; an MU
    /// class its declared attributes. Rows add up along the classes: a row replaces a class's on
    /// the same attribute, and "off" switches it off.
    #[schemars(extend("minProperties" = 1))]
    pub on_change: Option<std::collections::BTreeMap<String, ObserverRowFile>>,
    /// Table: its columns, in order. A derived class or an instance that gives its own replaces them
    /// all, and has to give `rows` that go with them.
    pub columns: Option<Vec<ColumnFile>>,
    /// List: the type of its values, as a column's `type`, but no table. Float by default.
    pub value_type: Option<CellTypeFile>,
    /// Table: the heading of the column whose entries find a row, each entry there once, or
    /// `none`, which leaves its rows to be found by their number. The first column by default.
    pub row_index: Option<String>,
    /// Table: its rows, each a list with a cell for each column, `null` for an empty one. List: its
    /// values. A derived class or an instance that gives its own replaces them all.
    pub rows: Option<Vec<CellFile>>,
    /// Table, List: the CSV file that belongs to its rows, a path beside the crabsim file or a full one.
    /// Only a note: crabsim reads or writes a file when asked, never by this. Code that names no file
    /// means this one.
    #[schemars(extend("pattern" = r"\.[cC][sS][vV]$"))]
    pub csv_file: Option<String>,
    /// Table, List: where the CSV files go that code writes from it during a run. `per_run` by default.
    pub csv_writes: Option<CsvWritesFile>,
    /// Table, List: whether Reset takes back what code changed in it. True by default. False keeps
    /// every change in the model.
    pub reset_to_default: Option<bool>,
    /// Table, List: how many rows it may have while code adds some, 100,000 by default. A run that
    /// would pass it ends.
    #[schemars(range(min = 1, max = 4294967295_u64))]
    pub row_limit: Option<u64>,
    /// Attributes of the user's own that the class or one it derives from declares, each by its name.
    #[serde(flatten)]
    pub own_values: std::collections::BTreeMap<String, OwnGivenFile>,
}

/// One of a table's columns: its heading, one of `name`, `object` and `class`, and the type of its
/// cells.
#[derive(JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ColumnFile {
    /// A heading of its own, such as `Part`. Not `this`, `mu.class` or `none`, no `#` at its start
    /// and no `,`, `[` or `]` in it.
    pub name: Option<String>,
    /// An instance, which finds the column by `this` or its name.
    pub object: Option<String>,
    /// A class or MU class. `mu.class` finds it for its MUs and for those of classes derived from
    /// it that have no column of their own.
    pub class: Option<String>,
    #[serde(rename = "type")]
    pub kind: CellTypeFile,
    /// With type `Table`: the columns of the table in each of its cells.
    pub columns: Option<Vec<ColumnFile>>,
    /// With type `Table`: the row index of the table in each of its cells.
    pub row_index: Option<String>,
}

/// The type of a column's cells: one an attribute of the user's own can have, `Class`, any class, or
/// `Class<class>`, that one or one derived from it, or `Table` or `List<Time>`, a table or list in each
/// cell.
#[derive(JsonSchema)]
#[schemars(extend("pattern" = r"^\s*(([Oo]bject|[Cc]lass|[Ll]ist)\s*<.+>|([a-z][a-z0-9_]*(@\d+)?/)?[A-Za-z][A-Za-z0-9_]*)\s*$"))]
pub struct CellTypeFile(pub String);

/// A table's row, a list with a cell for each column, or a cell or a list's value: one of its type,
/// written as an attribute's, a class's name for a Class, `null` for none, or a list, the rows or
/// values of the table or list in it.
#[derive(JsonSchema)]
#[serde(untagged)]
pub enum CellFile {
    // `tidy` takes a type of null out of every choice, where a file leaves the field out.
    #[schemars(schema_with = "no_value")]
    Empty,
    Value(OwnValueFile),
    Cells(Vec<CellFile>),
}

fn no_value(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
    schemars::json_schema!({ "const": null })
}

/// One of an Indexing table's places.
#[derive(JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TablePlaceFile {
    /// How long an MU on this place is worked on, "0" for a place that only carries.
    pub process_time: Time,
}

/// One step of a work plan.
#[derive(JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WorkStepFile {
    /// Where the MU goes: an instance, or a class standing for any of its instances (ADR 0025).
    pub at: String,
    /// How long a Station there works on it. Only for a step that can be a Station. Without it,
    /// the Station's own process time.
    pub process_time: Option<Time>,
}

/// One piece of a conveyor's path: exactly one of a straight, an arc, a transition curve and a
/// helix. Angles and turns are positive to the left, the way rotation turns, and negative to the
/// right. A `rise` is the change in height over the segment in metres, negative falling.
#[derive(JsonSchema)]
#[serde(untagged)]
pub enum SegmentFile {
    Straight(StraightSegmentFile),
    Arc(ArcSegmentFile),
    Transition(TransitionSegmentFile),
    Helix(HelixSegmentFile),
}

#[derive(JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StraightSegmentFile {
    /// Straight on: its length in metres, or its length and rise.
    pub straight: StraightFile,
}

#[derive(JsonSchema)]
#[serde(untagged)]
pub enum StraightFile {
    Length(Metres),
    Rising(RisingStraightFile),
}

#[derive(JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RisingStraightFile {
    /// Its length in plan, in metres.
    pub length: Metres,
    pub rise: Option<AnyMetres>,
}

#[derive(JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ArcSegmentFile {
    pub arc: ArcFile,
}

#[derive(JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ArcFile {
    /// Its radius in plan, in metres, more than half the conveyor's width.
    pub radius: Metres,
    /// How far it turns, in degrees, not 0: positive to the left.
    pub angle: Degrees,
    pub rise: Option<AnyMetres>,
}

#[derive(JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TransitionSegmentFile {
    /// A clothoid, its bend changing evenly from the bend the segment before ended with, or
    /// straight for the first, to `to_radius`.
    pub transition: TransitionFile,
}

#[derive(JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TransitionFile {
    /// Its length in plan, in metres.
    pub length: Metres,
    /// The radius it eases to in metres, positive to the left, or "straight".
    pub to_radius: ToRadiusFile,
    pub rise: Option<AnyMetres>,
}

#[derive(JsonSchema)]
#[serde(untagged)]
pub enum ToRadiusFile {
    Radius(AnyMetres),
    Straight(StraightWordFile),
}

#[derive(JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StraightWordFile {
    Straight,
}

#[derive(JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HelixSegmentFile {
    pub helix: HelixFile,
}

#[derive(JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HelixFile {
    /// Its radius in plan, in metres.
    pub radius: Metres,
    /// How many times it turns, not 0: positive to the left.
    pub turns: f64,
    /// How far it climbs over its turns, in metres, not 0: negative falling. A flat turn is an
    /// arc.
    pub rise: AnyMetres,
}

#[derive(JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DirectionFile {
    /// From the path's first segment to its last.
    Forward,
    /// From the path's last segment to its first.
    Backward,
}

/// A Source's own values for the MUs it makes, each changing its MU class's when set. Any other key
/// is one of the MU class's own attributes (ADR 0036), with a value of its type or
/// `{"from": "sequence"}` for an Int counting 1, 2, 3 and on.
#[derive(JsonSchema)]
pub struct MuValuesFile {
    /// In metres, above 0.
    pub length: Option<Metres>,
    /// In metres, above 0.
    pub width: Option<Metres>,
    /// A share of its length from its front, from 0% to 100%.
    pub booking_point: Option<BookingPointFile>,
    /// Its own work plan for the MUs it makes, in place of its MU class's (ADR 0026).
    pub work_plan: Option<Vec<WorkStepFile>>,
    #[serde(flatten)]
    pub attributes: std::collections::BTreeMap<String, SourceMuValueFile>,
}

/// A value a Source gives an MU attribute: one for every MU, or a sequence.
#[derive(JsonSchema)]
#[serde(untagged)]
pub enum SourceMuValueFile {
    Value(OwnValueFile),
    Sequence(SequenceFile),
}

/// 1 for the Source's first MU, 2 for its second and on: only for an Int attribute.
#[derive(JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SequenceFile {
    pub from: SequenceFromFile,
}

#[derive(JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SequenceFromFile {
    Sequence,
}

/// The value of an attribute of the user's own, of its declared type: a number for an Int or a
/// Float, true or false for a Bool, a time for a Time, as text or a number of seconds, a share as
/// text such as `"97%"`, a length, speed or angle as a number in m, m/s or degrees or as text with
/// its unit, text for a String, one of its words for an enum, and an instance's name for an Object,
/// empty for none.
#[derive(JsonSchema)]
#[serde(untagged)]
pub enum OwnValueFile {
    Number(f64),
    Bool(bool),
    Text(String),
}

/// What an attribute of the user's own starts with: a value, or for a `Table` its rows and for a
/// `List` its values.
#[derive(JsonSchema)]
#[serde(untagged)]
pub enum OwnGivenFile {
    Value(OwnValueFile),
    Rows(Vec<CellFile>),
}

/// An attribute of the user's own that a class declares.
#[derive(JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct OwnAttributeFile {
    #[serde(rename = "type")]
    pub kind: OwnAttributeTypeFile,
    /// Type `Table`: its columns, as a Table's.
    pub columns: Option<Vec<ColumnFile>>,
    /// Type `Table`: its row index, as a Table's.
    pub row_index: Option<String>,
    /// Types `Table` and `List`: as a Table's.
    pub csv_writes: Option<CsvWritesFile>,
    /// Types `Table` and `List`: as a Table's.
    pub reset_to_default: Option<bool>,
    /// Types `Table` and `List`: as a Table's.
    #[schemars(range(min = 1, max = 4294967295_u64))]
    pub row_limit: Option<u64>,
    /// The value it starts a run with on every object or MU of the class, unless a derived class,
    /// an instance or a Source gives another. 0, false, 0 s, no text, no object or an enum's first
    /// word by default. Reset puts it back.
    pub default: Option<OwnGivenFile>,
}

/// The type of an attribute of the user's own (ADR 0044): `Int`, `Float`, `Bool`, `Time`, `Length`,
/// `Speed`, `Share`, `Angle`, `String`, `Object`, an instance, or `Object<class>`, one of that class
/// or derived from it, `Table`, `List<Time>` or a list of another of these but the last two, or the
/// name of an enum the model or a library it uses defines, such as `Colour` or `conveyors/Colour`.
/// An MU class's is no table or list. Read in any case, and `text`, its name before version 5, as
/// `String`.
#[derive(JsonSchema)]
#[schemars(extend("pattern" = r"^\s*([Oo]bject\s*<[^<>]+>|[Ll]ist\s*<.+>|([a-z][a-z0-9_]*(@\d+)?/)?[A-Za-z][A-Za-z0-9_]*)\s*$"))]
pub struct OwnAttributeTypeFile(pub String);

/// The MUs an Assembly station's main MU or a part entry takes: those coming in by an entrance,
/// counted from 1, or those of an MU class and the classes derived from it. One of the two.
#[derive(JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ChooseFile {
    #[schemars(range(min = 1))]
    pub entrance: Option<u32>,
    pub class: Option<String>,
}

/// One of an Assembly station's part entries.
#[derive(JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PartFile {
    /// Parts coming in by this entrance, counted from 1. Or `class`.
    #[schemars(range(min = 1))]
    pub entrance: Option<u32>,
    /// Parts of this MU class or one derived from it. Or `entrance`.
    pub class: Option<String>,
    /// How many: a number, 1 by default, or `"mu.<attribute>"`, the main MU's value of an int
    /// attribute.
    pub count: Option<PartCountFile>,
    /// Each part's own process time: with start each_part worked as it is loaded, with all_parts
    /// added to the station's when its time is sum. None by default.
    pub process_time: Option<Time>,
    /// An attribute each part must share with the main MU, such as `order`. A part that doesn't
    /// waits in front, and a Buffer in front offers the next that does.
    #[serde(rename = "match")]
    pub matching: Option<String>,
}

#[derive(JsonSchema)]
#[serde(untagged)]
pub enum PartCountFile {
    Fixed(u32),
    #[schemars(extend("pattern" = r"^mu\.[A-Za-z][A-Za-z0-9_]*$"))]
    Attribute(String),
}

#[derive(JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PartsTimeFile {
    /// The station's own process time alone.
    Station,
    /// The station's own process time and each part entry's for each of its parts.
    Sum,
}

/// One of a Disassembly station's unload entries.
#[derive(JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UnloadFile {
    /// MUs of this MU class or one derived from it, at any depth of the load. Or `where`.
    pub class: Option<String>,
    /// MUs whose attribute has this value, at any depth of the load. Or `class`.
    #[serde(rename = "where")]
    pub condition: Option<UnloadWhereFile>,
    /// 1, `"up to <n>"` or `"all"`, all by default.
    pub count: Option<UnloadCountFile>,
    /// The exit they leave by, counted from 1.
    #[schemars(range(min = 1))]
    pub exit: u32,
}

#[derive(JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UnloadWhereFile {
    pub attribute: String,
    pub equals: OwnValueFile,
}

#[derive(JsonSchema)]
#[serde(untagged)]
pub enum UnloadCountFile {
    One(OneFile),
    #[schemars(extend("pattern" = r"^(all|up to [1-9][0-9]*)$"))]
    Text(String),
}

#[derive(JsonSchema)]
#[schemars(extend("const" = 1))]
pub struct OneFile(pub u64);

/// A carrier's places along each axis, each from 1, 1 where left out.
#[derive(JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CarrierFile {
    #[schemars(range(min = 1))]
    pub x: Option<u32>,
    #[schemars(range(min = 1))]
    pub y: Option<u32>,
    #[schemars(range(min = 1))]
    pub z: Option<u32>,
}

/// A whole number from 1, or `"unlimited"`: it then takes every MU and grows as far as it's
/// filled. -1 is read as unlimited too, and saved as `"unlimited"`.
#[derive(JsonSchema)]
#[serde(untagged)]
pub enum CapacityFile {
    Limited(FromOne),
    Unlimited(UnlimitedFile),
    MinusOne(MinusOne),
    Carrier(CarrierFile),
}

#[derive(JsonSchema)]
#[schemars(extend("minimum" = 1))]
pub struct FromOne(pub u64);

#[derive(JsonSchema)]
#[schemars(extend("const" = -1))]
pub struct MinusOne(pub i64);

#[derive(JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum UnlimitedFile {
    Unlimited,
}

#[derive(JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StartFile {
    /// Each MU starts on entry, with its own process time.
    Individual,
    /// Work begins when the Station is full, and its entrance stays closed until it is empty.
    Batch,
    /// AssemblyStation: work begins once every part is on the main MU.
    AllParts,
    /// AssemblyStation: each part is worked as it is loaded.
    EachPart,
}

#[derive(JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ExitStrategyFile {
    /// The MU that came in first.
    FirstInFirstOut,
    /// The MU that came in last, as from a stack.
    LastInFirstOut,
}

#[derive(JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CsvWritesFile {
    /// The file itself from a run in the window or a single run, and one for each observation of an
    /// experiment or a scenario's check, kept with the run.
    PerRun,
    /// The file itself also from the first observation of an experiment or check.
    Always,
    /// Nowhere: the code runs as it does otherwise, and no file is written.
    Never,
}

/// `"round_robin"`, each successor in turn, weighted: the best-ranked successor that can take
/// the MU, those ranking equal taking turns, or by destination: only the successors from which
/// the MU's next destination can be reached, and among them `then`.
#[derive(JsonSchema)]
#[serde(untagged)]
pub enum DistributionFile {
    RoundRobin(RoundRobinFile),
    Weighted(WeightedFile),
    ByDestination(ByDestinationFile),
    Code(CodeDistributionFile),
    Rules(RulesDistributionFile),
}

/// A Station's process time: one time for every MU, or a time by MU, by lines or by code.
#[derive(JsonSchema)]
#[serde(untagged)]
pub enum ProcessTimeFile {
    Time(Time),
    Rules(ProcessTimeRulesFile),
    Code(ProcessTimeCodeFile),
    Table(ProcessTimeTableFile),
}

/// A Station's process time from a table's cell (ADR 0044), read once for each MU as it enters. A
/// work plan step's own time wins for an MU on plan.
#[derive(JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProcessTimeTableFile {
    /// The cell, `<table>[<column>, <row>]`, such as `Cycle times[this, mu.class]`, or `<list>[#2]`. A column is one's heading, a row an entry of the row index, both also `this`, `mu.class`, `mu.<attribute>`, `this.<attribute>`, `<instance>.<attribute>` or a number from 1, `#2`. The table is an instance, or an attribute, `this.<attribute>`. A cell holding a table is read on in it: `[<column>, <row>][<column>, <row>]`.
    pub table: String,
    /// The Station's own time: what a weighted strategy weighs, and what applies to an MU the
    /// Station starts with.
    pub default: Time,
}

/// A Station's process time by a code function (ADR 0044), asked once for each MU as it enters,
/// which gives back a `Time`. A work plan step's own time wins for an MU on plan. Not together with
/// `rules`.
#[derive(JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProcessTimeCodeFile {
    pub code: CodeCallFile,
    /// The Station's own time: what a weighted strategy weighs, and what applies to an MU the
    /// function isn't asked for, such as one the Station starts with.
    pub default: Time,
}

/// A Station's process time by MU (ADR 0030), as when/then lines read in order as an MU enters,
/// the first that holds giving its time. A work plan step's own time wins for an MU on plan.
#[derive(JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProcessTimeRulesFile {
    /// The lines, such as `when class = Frame then 30s`, `when step = Deburr, Grind then 1:20` or `otherwise default`. Conditions as a distribution's rules have them, without `destination`, and `step = <class or instance>`, the MU's current step: `class = <MU class>`, `step = <class or instance>`, `time of day <comparison> <hh:mm>`, `<instance>.state now = <state>`, `<instance>.<figure> <now|since start|last <time>> <comparison> <value or figure>`, `mu.<attribute> <comparison> <value>`, or an attribute of the object's own, `this.<attribute> <comparison> <value>`, or of another's, `<instance>.<attribute>`, whose value may be another attribute, such as `mu.weight > this.limit`, joined by `and` and `or`. A line's time has its unit, such as `30s`, `2min` or `1:30`, or is `default`, the Station's own.
    #[schemars(length(min = 1))]
    pub rules: Vec<String>,
    /// The Station's own time: what `default` means, what applies when no line holds, and what an
    /// intervention changes and a weighted strategy weighs.
    pub default: Time,
}

/// A distribution by when/then rules (ADR 0030), read in order, the first that holds deciding:
/// `when <conditions> then <action>`, or `otherwise <action>` for one that always holds.
#[derive(JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RulesDistributionFile {
    /// The lines, such as `when class = Frame then smallest working_share last 30min of Line A, Line B among those free`, `when time of day >= 22:00 then to Night shift` or `otherwise default`. Conditions: `class = <MU class>`, `destination = <destination>`, `step = <class or instance>` (the MU's current step), `time of day <comparison> <hh:mm>`, `<instance>.state now = <state>`, `<instance>.<figure> <now|since start|last <time>> <comparison> <value or figure>`, `mu.<attribute> <comparison> <value>`, or an attribute of the object's own, `this.<attribute> <comparison> <value>`, or of another's, `<instance>.<attribute>`, whose value may be another attribute, such as `mu.weight > this.limit`, joined by `and` and `or`. Actions: `to <successor>`, `smallest` or `largest <figure> <scope> [of <successors>] [among those free|and wait]`, `round robin [among <successors>]`, `weighted among <successors>` or `default`.
    #[schemars(length(min = 1))]
    pub rules: Vec<String>,
    /// The strategy `default` means, and that decides when no line holds. Round robin when left
    /// out.
    pub default: Option<CodeDefaultFile>,
}

/// The strategy that chooses among the successors that reach the MU's destination.
#[derive(JsonSchema)]
#[serde(untagged)]
pub enum ThenFile {
    RoundRobin(RoundRobinFile),
    Weighted(WeightedFile),
}

#[derive(JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ByDestinationFile {
    pub by_destination: ByDestinationFields,
}

#[derive(JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ByDestinationFields {
    /// Round robin or weighted. Round robin when left out.
    pub then: Option<ThenFile>,
}

#[derive(JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RoundRobinFile {
    RoundRobin,
}

#[derive(JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WeightedFile {
    pub weighted: WeightedFields,
}

#[derive(JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WeightedFields {
    /// What each object is weighed by, resolved through inheritance. An object without it weighs
    /// 0, such as a Drain for process_time.
    pub by: WeighByFile,
    /// Which totals rank first: smallest by default.
    pub order: Option<OrderFile>,
    /// What a successor is ranked by: `route`, its best route onward to a Drain with itself
    /// included, by default, or `successor`, its own weight only.
    pub rank: Option<RankFile>,
    /// The Drains a route may end in. Left out, every Drain counts. A name that isn't a Drain is
    /// ignored, and validate_model warns about it.
    #[schemars(length(min = 1))]
    pub drains: Option<Vec<String>>,
}

#[derive(JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum WeighByFile {
    ProcessTime,
    Interval,
    StartingMus,
    Capacity,
}

#[derive(JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum OrderFile {
    Smallest,
    Largest,
}

#[derive(JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RankFile {
    Route,
    Successor,
}

/// A note per state, each left out if there is nothing to say.
#[derive(JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StateNotesFile {
    /// Source, Station.
    #[schemars(length(min = 1))]
    pub busy: Option<String>,
    /// Buffer: it has MUs in it, none of which is kept from leaving.
    #[schemars(length(min = 1))]
    pub holding: Option<String>,
    /// Source, Station, Buffer.
    #[schemars(length(min = 1))]
    pub blocked: Option<String>,
    /// Station, Buffer, Drain.
    #[schemars(length(min = 1))]
    pub idle: Option<String>,
    /// Any object.
    #[schemars(length(min = 1))]
    pub failed: Option<String>,
    /// Any object: interrupted by hand.
    #[schemars(length(min = 1))]
    pub stopped: Option<String>,
    /// Any object: Stopped's name before ADR 0020, still read.
    #[schemars(length(min = 1))]
    pub forced_failure: Option<String>,
    /// Any object.
    #[schemars(length(min = 1))]
    pub paused: Option<String>,
    /// Station, Buffer, Drain: a place reserved for an MU a conveyor or a Station unloading is
    /// handing over.
    #[schemars(length(min = 1))]
    pub receiving: Option<String>,
    /// Station: taking an MU in, for its load time.
    #[schemars(length(min = 1))]
    pub loading: Option<String>,
    /// Station: handing a finished MU over, for its unload time.
    #[schemars(length(min = 1))]
    pub unloading: Option<String>,
}

/// Failure profiles: a list of named ones, which are independent of each other, or, as older files
/// have it, a single unnamed one, read as a list of one named "Failures".
#[derive(JsonSchema)]
#[serde(untagged)]
pub enum FailuresValue {
    List(Vec<FailureProfileFile>),
    One(FailuresFile),
}

/// One named failure profile.
#[derive(JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FailureProfileFile {
    /// Unique among the object's profiles.
    #[schemars(length(min = 1))]
    pub name: String,
    /// Its random-number stream within the object, 0 or more, unique there. Without one, its place
    /// in the list from 0.
    pub stream: Option<u64>,
    /// What counts down to its next failure. Simulation time by default.
    pub time_basis: Option<TimeBasisFile>,
    /// The share of time available, above 0% and below 100%. Left out when `time_between_failures` is
    /// given whole, with its mean, which sets it.
    pub availability: Option<AvailabilityFile>,
    pub repair_time: TimeDistributionFile,
    /// How the time from a repair to the next failure is drawn: exponential by default.
    pub time_between_failures: Option<TimeBetweenFailuresFile>,
}

/// How the time from a repair to the next failure is drawn.
#[derive(JsonSchema)]
#[serde(untagged)]
pub enum TimeBetweenFailuresFile {
    /// A shape, its mean following from the availability and the mean repair time.
    Shape(ShapeFile),
    /// Erlang with `k` phases, its mean following from the availability and the mean repair time.
    ErlangShape(ErlangShapeFile),
    /// A distribution given whole, with its mean, in place of `availability`.
    Given(TimeDistributionFile),
}

/// A shape for the time between failures that takes no value.
#[derive(JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum ShapeFile {
    /// Exponential: the default.
    Exponential,
    /// Always the same time.
    Constant,
}

/// Erlang with `k` phases, its mean following from the availability.
#[derive(JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ErlangShapeFile {
    pub erlang: ErlangKFile,
}

/// The phases of an Erlang shape.
#[derive(JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ErlangKFile {
    #[schemars(range(min = 1))]
    pub k: u64,
}

/// The kind of time that counts down to a failure profile's next failure.
#[derive(JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum TimeBasisFile {
    /// All time counts, whatever the object is doing.
    Simulation,
    /// All time but paused, idle and blocked included.
    Working,
    /// Only time busy, once however many MUs are in work: a Station or Source only.
    Processing,
}

/// Random failures. The time between failures follows from the availability and the repair time.
#[derive(JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FailuresFile {
    /// The share of time available, above 0% and below 100%.
    pub availability: AvailabilityFile,
    pub repair_time: TimeDistributionFile,
}

/// How long a repair, or the time between failures, takes: exactly one of these.
#[derive(JsonSchema)]
#[serde(rename_all = "lowercase", deny_unknown_fields)]
pub enum TimeDistributionFile {
    /// Always the same time, above 0.
    Constant(Time),
    /// Evenly spread between `min` and `max`.
    Uniform { min: Time, max: Time },
    /// Normally distributed with this mean and standard deviation.
    Normal { mean: Time, std: Time },
    /// Erlang distributed with this mean and shape `k`.
    Erlang {
        mean: Time,
        #[schemars(range(min = 1))]
        k: u64,
    },
    /// Exponentially distributed with this mean.
    Exponential { mean: Time },
}

/// An object's size and rotation.
#[derive(JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DimensionsFile {
    pub length: Metres,
    pub width: Metres,
    pub height: Metres,
    /// Around the vertical axis, 0 if left out.
    pub rotation_degrees: Option<Degrees>,
}

/// The JSON Schema of a model file.
pub fn schema() -> Value {
    let generator = schemars::generate::SchemaSettings::draft2020_12().into_generator();
    let mut schema = serde_json::to_value(generator.into_root_schema_for::<ModelFile>()).expect("a schema always serialises");
    tidy(&mut schema);
    schema["properties"]["format_version"]["enum"] = std::iter::once(crate::FORMAT_VERSION).chain(crate::OLDER_VERSIONS).collect();
    schema
}

/// `schemars` lets an `Option` field be `null`, but a file leaves the field out instead, and
/// crabsim refuses `null`. So this takes `null` out of every choice of types. It also joins the
/// lines of descriptions, which come from wrapped doc comments.
fn tidy(value: &mut Value) {
    match value {
        Value::Object(fields) => {
            if let Some(Value::Array(types)) = fields.get_mut("type") {
                types.retain(|kind| kind != "null");
                if types.len() == 1 {
                    let only = types.remove(0);
                    fields.insert("type".into(), only);
                }
            }
            if let Some(Value::Array(choices)) = fields.get_mut("anyOf") {
                choices.retain(|choice| choice.get("type").is_none_or(|kind| kind != "null"));
                if choices.len() == 1 {
                    let Value::Object(only) = choices.remove(0) else { unreachable!("a choice is a schema") };
                    fields.remove("anyOf");
                    fields.extend(only);
                }
            }
            if let Some(Value::String(description)) = fields.get_mut("description") {
                *description = description.replace('\n', " ");
            }
            fields.values_mut().for_each(tidy);
        }
        Value::Array(items) => items.iter_mut().for_each(tidy),
        _ => {}
    }
}

/// The JSON Schema of a library file (ADR 0040).
pub fn library_schema() -> Value {
    let generator = schemars::generate::SchemaSettings::draft2020_12().into_generator();
    let mut schema = serde_json::to_value(generator.into_root_schema_for::<LibraryFile>()).expect("a schema always serialises");
    tidy(&mut schema);
    schema
}

/// The library file's JSON Schema as the committed file `models/library-file.schema.json` holds
/// it.
pub fn library_schema_text() -> String {
    let mut text = serde_json::to_string_pretty(&library_schema()).expect("a schema always serialises");
    text.push('\n');
    text
}

/// The JSON Schema of a layout file (ADR 0046).
pub fn layout_schema() -> Value {
    let generator = schemars::generate::SchemaSettings::draft2020_12().into_generator();
    let mut schema = serde_json::to_value(generator.into_root_schema_for::<LayoutFile>()).expect("a schema always serialises");
    tidy(&mut schema);
    schema
}

/// The layout file's JSON Schema as the committed file `models/layout-file.schema.json` holds it.
pub fn layout_schema_text() -> String {
    let mut text = serde_json::to_string_pretty(&layout_schema()).expect("a schema always serialises");
    text.push('\n');
    text
}

/// The JSON Schema as the committed file `models/model-file.schema.json` holds it.
pub fn schema_text() -> String {
    let mut text = serde_json::to_string_pretty(&schema()).expect("a schema always serialises");
    text.push('\n');
    text
}
