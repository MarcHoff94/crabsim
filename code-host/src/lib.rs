//! crabsim's host for user code (ADR 0029, spec issue 156, PR 2): code modules, compiled to
//! WebAssembly and run by wasmtime in a sandbox, or Rust compiled natively for debugging, behind
//! the engine's `Hooks` trait, so the engine stays free of WebAssembly (ADR 0009).
//!
//! A `Library` holds the modules a model's hooks name, each with the functions it declares and
//! their parameters. `Library::bind` checks a hook's function and parameter values against them,
//! and `Code` runs the bound functions for a run: one instance of each module for the run, its
//! memory kept between calls, cleared at Reset and copied into every checkpoint. The interface
//! between crabsim and a module is in `docs/design/code-interface.md`, versioned by
//! `INTERFACE_VERSION`.

pub mod debug;
mod host;
mod lines;
pub mod native;
pub mod terms;
mod wasm;

use crabsim::hooks::{CallKind, Decision, HookCall, HookError, Hooks, Lifecycle, Observed};
use crabsim::{HookRun, ModelDescription, ObjectKind, SimTime, TriggerPoint, Type};
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub use host::{state_name_code, Host};
use host::Given;

/// The version of the interface between crabsim and a code module. A module built against
/// another is refused when it loads.
pub const INTERFACE_VERSION: u32 = 1;

/// What was added to the interface since its version began, which a module built before still
/// works without (`docs/design/code-interface.md`): 1, observers' calls (ADR 0038); 2, observers'
/// rows, each call giving its attribute's old and new value (`Change<T>`, ADR 0038 as amended on
/// 2026-12-17); 3, functions declaring what they give back and giving values, a process time by
/// code, the types `Length`, `Speed`, `Share` and `Angle`, and objects' own attributes; 4, tables
/// and classes (ADR 0044); 5, searching, sorting and changing a table's rows, and what a table's
/// refusal is about (ADR 0047); 6, reading and writing CSV files (ADR 0047).
/// A module declares its functions with `1.<addition>`, or `1` for none, and a
/// function of a module built before an addition can't be named where it would get that
/// addition's calls.
pub const INTERFACE_ADDITION: u32 = 6;

/// The addition an observer's function needs (`CallKind::Changed` with old and new values): a
/// module built with addition 1 read an observer's call as an entry and a truth.
pub const OBSERVERS_ADDITION: u32 = 2;

/// The addition from which a function declares what it gives back (`Signature::gives`): a module
/// built before runs as it did, with `Gives::Unknown` for each function until it is built again.
pub const GIVES_ADDITION: u32 = 3;

/// The fuel a call may burn by default, in WebAssembly instructions: enough for any reasonable
/// hook, and a loop that never ends is found in a fraction of a second.
pub const DEFAULT_FUEL_PER_CALL: u64 = 10_000_000;

/// The memory a module's instance may take by default: 64 MiB.
pub const DEFAULT_MEMORY_LIMIT: usize = 64 << 20;

/// A parameter a function declares.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Parameter {
    pub name: String,
    /// The type of its value, or of the old and the new one for a change.
    pub ty: Type,
    /// Whether it is the old and new value of the attribute an observer's row observes
    /// (`Change<T>`), given by the call, not by the model: at most one per function.
    pub change: bool,
}

impl Parameter {
    /// Reads a parameter's type as a module declares it, `Int` or `Change<Bool>`: the type, and
    /// whether it is a change of it. None for a type a parameter can't have.
    fn read(text: &str) -> Option<(Type, bool)> {
        let no_enum = |_: &str| None;
        let changes = text.split_once('<').filter(|(name, _)| name.trim().eq_ignore_ascii_case("change"));
        if let Some((_, rest)) = changes {
            let ty = Type::read(rest.strip_suffix('>')?, &no_enum)?;
            return (is_single(&ty) || ty == Type::state()).then_some((ty, true));
        }
        let ty = Type::read(text, &no_enum)?;
        is_single(&ty).then_some((ty, false))
    }
}

/// Whether it is a type a parameter, a change or an own attribute can have in code: a single value
/// of a type the guest crate has.
fn is_single(ty: &Type) -> bool {
    matches!(ty, Type::Int | Type::Float | Type::Bool | Type::Time | Type::Object(None) | Type::String | Type::Length | Type::Speed | Type::Share | Type::Angle)
}

impl std::fmt::Display for Parameter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.change { write!(f, "{}: Change<{}>", self.name, self.ty) } else { write!(f, "{}: {}", self.name, self.ty) }
    }
}

/// What a function gives back, as its module declares it (addition 3, ADR 0044).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Gives {
    /// Its module was built before functions declared it: build it again.
    Unknown,
    /// Nothing: a hook that acts, such as on entry.
    Nothing,
    /// Where an MU goes: a distribution's `Answer`.
    Answer,
    /// A value of this type, such as a process time's `Time`. Never a `String`.
    Value(Type),
}

impl Gives {
    /// Reads it as a module declares it after `->`: `()`, `Answer` or a type.
    fn read(text: &str) -> Option<Gives> {
        match text {
            "()" => Some(Gives::Nothing),
            "Answer" => Some(Gives::Answer),
            _ => Type::read(text, &|_: &str| None).filter(|ty| is_single(ty) && *ty != Type::String).map(Gives::Value),
        }
    }

    /// The type of the value it gives, if it is known to give one.
    pub fn value(&self) -> Option<&Type> {
        match self {
            Gives::Value(ty) => Some(ty),
            _ => None,
        }
    }
}

impl std::fmt::Display for Gives {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Gives::Unknown => f.write_str("unknown"),
            Gives::Nothing => f.write_str("nothing"),
            Gives::Answer => f.write_str("Answer"),
            Gives::Value(ty) => ty.fmt(f),
        }
    }
}

/// A function a module declares, with its parameters in order and what it gives back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Signature {
    pub name: String,
    pub parameters: Vec<Parameter>,
    pub gives: Gives,
}

impl Signature {
    /// Reads a signature as a module declares it: `every_nth(n:Int,left:Object)->Answer`, or
    /// without `->` and what it gives back, as a module built before addition 3 does.
    pub fn parse(text: &str) -> Result<Signature, String> {
        let text = text.trim();
        let (text, gives) = match text.rsplit_once("->") {
            Some((call, gives)) => {
                let known = Gives::read(gives.trim())
                    .ok_or_else(|| format!("`{}` gives back `{}`, which isn't an Answer, nothing, Int, Float, Bool, Time, Length, Speed, Share, Angle or Object", call.trim(), gives.trim()))?;
                (call.trim(), known)
            }
            None => (text, Gives::Unknown),
        };
        let (name, rest) = text.split_once('(').ok_or_else(|| format!("`{text}` has no parameter list"))?;
        let list = rest.strip_suffix(')').ok_or_else(|| format!("`{text}` doesn't end with `)`"))?;
        let name = name.trim();
        if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            return Err(format!("`{name}` isn't a function's name"));
        }
        let mut parameters: Vec<Parameter> = Vec::new();
        for part in list.split(',').map(str::trim).filter(|part| !part.is_empty()) {
            let (param, ty) = part.split_once(':').ok_or_else(|| format!("parameter `{part}` of `{name}` has no type"))?;
            let (ty, change) = Parameter::read(ty.trim())
                .ok_or_else(|| format!("parameter `{param}` of `{name}` has type `{}`, which isn't Int, Float, Bool, Time, Length, Speed, Share, Angle, Object, String or a Change of one of them or of State", ty.trim()))?;
            let param = param.trim().to_string();
            if parameters.iter().any(|other| other.name == param) {
                return Err(format!("`{name}` has two parameters named `{param}`"));
            }
            if change && parameters.iter().any(|other| other.change) {
                return Err(format!("`{name}` takes two changes: an observer's function observes one attribute"));
            }
            parameters.push(Parameter { name: param, ty, change });
        }
        Ok(Signature { name: name.to_string(), parameters, gives })
    }

    /// The type of the change it takes, if it can be an observer's function: its `Change<T>`.
    pub fn observes(&self) -> Option<&Type> {
        self.parameters.iter().find(|parameter| parameter.change).map(|parameter| &parameter.ty)
    }
}

impl std::fmt::Display for Signature {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let parameters: Vec<String> = self.parameters.iter().map(Parameter::to_string).collect();
        write!(f, "{}({})", self.name, parameters.join(", "))
    }
}

/// A parameter's value for one hook. A bool, a time and an object pass as `Int`, a length, speed,
/// share or angle as `Float`, in metres, metres a second, 1 for the whole and degrees.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Int(i64),
    Float(f64),
    Text(String),
    /// A function's `Change<T>`, which the call gives.
    Change,
}

/// A module in a library: compiled WebAssembly or Rust compiled natively.
pub struct Module {
    name: String,
    hash: String,
    signatures: Vec<Signature>,
    /// The interface's additions it was built with.
    addition: u32,
    kind: ModuleKind,
}

enum ModuleKind {
    /// Compiled, with the bytes it was compiled from.
    Wasm(Arc<wasm::Compiled>, Arc<[u8]>),
    Native(Vec<native::NativeFunction>),
}

impl Module {
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The SHA-256 of its file, in hex, which a run records so it can be told which code ran.
    /// `native` for a native module.
    pub fn hash(&self) -> &str {
        &self.hash
    }

    /// The functions it declares, in its own order.
    pub fn functions(&self) -> &[Signature] {
        &self.signatures
    }

    pub fn function(&self, name: &str) -> Option<&Signature> {
        self.signatures.iter().find(|signature| signature.name == name)
    }

    /// The interface's additions it was built with (`INTERFACE_ADDITION`): a native module is
    /// built with this crabsim, so it has them all.
    pub fn addition(&self) -> u32 {
        self.addition
    }

    pub fn is_native(&self) -> bool {
        matches!(self.kind, ModuleKind::Native(_))
    }
}

/// The code modules a model's hooks name.
#[derive(Default)]
pub struct Library {
    wasm: Option<wasm::Runtime>,
    modules: Vec<Module>,
    /// Whether its WebAssembly can stop at lines (`for_debugging`).
    debugging: bool,
}

impl Library {
    pub fn new() -> Library {
        Library::default()
    }

    /// Loads `<name>.wasm` from a models folder's `code/` folder, unless it is loaded already.
    pub fn load_from(&mut self, code_folder: &Path, name: &str) -> Result<(), String> {
        if self.module(name).is_some() {
            return Ok(());
        }
        let path = code_folder.join(format!("{name}.wasm"));
        let bytes = std::fs::read(&path).map_err(|error| match error.kind() {
            std::io::ErrorKind::NotFound => format!("there is no code module `{name}`: no file code/{name}.wasm"),
            _ => format!("code/{name}.wasm can't be read: {error}"),
        })?;
        self.load_wasm(name, &bytes)
    }

    /// Loads a WebAssembly module from its bytes, under a name.
    pub fn load_wasm(&mut self, name: &str, bytes: &[u8]) -> Result<(), String> {
        if self.module(name).is_some() {
            return Err(format!("there are two code modules named `{name}`"));
        }
        let compiled = self.compile(name, bytes)?;
        let signatures = compiled.signatures.clone();
        let addition = compiled.addition;
        self.modules.push(Module { name: name.to_string(), hash: sha256_hex(bytes), signatures, addition, kind: ModuleKind::Wasm(Arc::new(compiled), Arc::from(bytes)) });
        Ok(())
    }

    fn compile(&mut self, name: &str, bytes: &[u8]) -> Result<wasm::Compiled, String> {
        let debugging = self.debugging;
        let runtime = match &mut self.wasm {
            Some(runtime) => runtime,
            None => self.wasm.insert(wasm::Runtime::new(debugging)?),
        };
        runtime.compile(bytes).map_err(|error| format!("code module `{name}`: {error}"))
    }

    /// The same modules, for a debugger (spec issue 156, PR 3c-2): run so that a module with debug
    /// information can stop at its lines, each WebAssembly module compiled from what `debug_build`
    /// gives for its name, such as a build of its sources with debug information, or else from
    /// its own bytes. A build must declare the same functions. Each module keeps its own hash, the
    /// code a run records.
    pub fn for_debugging(&self, debug_build: &dyn Fn(&str) -> Option<Vec<u8>>) -> Result<Library, String> {
        let mut library = Library { debugging: true, ..Library::default() };
        for module in &self.modules {
            let kind = match &module.kind {
                ModuleKind::Wasm(_, bytes) => {
                    let bytes: Arc<[u8]> = debug_build(&module.name).map_or_else(|| bytes.clone(), Arc::from);
                    let compiled = library.compile(&module.name, &bytes)?;
                    // What each gives back aside: a module built before functions declared it is
                    // built for debugging with the bindings of now.
                    let same = compiled.signatures.len() == module.signatures.len()
                        && compiled.signatures.iter().zip(&module.signatures).all(|(built, declared)| built.name == declared.name && built.parameters == declared.parameters);
                    if !same {
                        return Err(format!("the build of code module `{}` with debug information declares other functions than its .wasm: build it again", module.name));
                    }
                    ModuleKind::Wasm(Arc::new(compiled), bytes)
                }
                ModuleKind::Native(functions) => ModuleKind::Native(functions.clone()),
            };
            library.modules.push(Module { name: module.name.clone(), hash: module.hash.clone(), signatures: module.signatures.clone(), addition: module.addition, kind });
        }
        Ok(library)
    }

    /// Whether a module carries debug information, so a library made by `for_debugging` can stop
    /// at its lines: given its bytes.
    pub fn has_debug_information(bytes: &[u8]) -> bool {
        wasmparser::Parser::new(0).parse_all(bytes).any(|payload| matches!(payload, Ok(wasmparser::Payload::CustomSection(section)) if section.name() == ".debug_info"))
    }

    /// The functions a WebAssembly module declares, from its bytes: in milliseconds, since nothing
    /// is compiled, so whether crabsim can run the module isn't checked, and one declaring none
    /// gives none.
    pub fn declared_functions(bytes: &[u8]) -> Result<Vec<Signature>, String> {
        wasm::declared(bytes)
    }

    /// The interface's additions the module in `bytes` was built with (`Module::addition`), read
    /// without compiling it, or `None` for bytes that aren't a module of this interface version. A
    /// module built with later additions than this crabsim's says so too, though it doesn't load.
    pub fn addition_of(bytes: &[u8]) -> Option<u32> {
        wasm::addition_of(bytes)
    }

    /// Adds a module of Rust compiled natively, which runs in crabsim's own process, unsandboxed
    /// and without fuel, for debugging hooks in the user's own `cargo test` (spec issue 156).
    pub fn add_native(&mut self, module: native::NativeModule) -> Result<(), String> {
        if self.module(&module.name).is_some() {
            return Err(format!("there are two code modules named `{}`", module.name));
        }
        let (signatures, functions) = module.functions.into_iter().unzip();
        self.modules.push(Module { name: module.name, hash: "native".to_string(), signatures, addition: INTERFACE_ADDITION, kind: ModuleKind::Native(functions) });
        Ok(())
    }

    pub fn module(&self, name: &str) -> Option<&Module> {
        self.modules.iter().find(|module| module.name == name)
    }

    pub fn modules(&self) -> &[Module] {
        &self.modules
    }

    /// Checks a hook's function, `<module>.<function>`, and its parameter values, given as JSON,
    /// against what the module declares. An object parameter's instance name is found through
    /// `object`, so a misspelled name is a problem now rather than in the run. Every problem is
    /// returned, each with the parameter it is about, if any.
    pub fn bind(&self, function: &str, with: &serde_json::Map<String, serde_json::Value>, object: &dyn Fn(&str) -> Option<u32>) -> Result<Binding, Vec<BindProblem>> {
        let problem = |parameter: Option<&str>, message: String| BindProblem { parameter: parameter.map(str::to_string), message };
        let Some((module_name, function_name)) = function.split_once('.') else {
            return Err(vec![problem(None, format!("`{function}` isn't `<module>.<function>`"))]);
        };
        let Some(module) = self.module(module_name) else {
            return Err(vec![problem(None, format!("there is no code module `{module_name}`"))]);
        };
        let Some(signature) = module.function(function_name) else {
            let known: Vec<&str> = module.signatures.iter().map(|signature| signature.name.as_str()).collect();
            return Err(vec![problem(None, format!("code module `{module_name}` has no function `{function_name}`; it has {}", if known.is_empty() { "none".to_string() } else { known.join(", ") }))]);
        };
        let mut problems = Vec::new();
        for name in with.keys() {
            if signature.parameters.iter().all(|parameter| &parameter.name != name) {
                problems.push(problem(Some(name), format!("`{function}` has no parameter `{name}`; its parameters are {signature}")));
            }
        }
        let mut values = Vec::new();
        for parameter in &signature.parameters {
            let name = parameter.name.as_str();
            if parameter.change {
                if with.contains_key(name) {
                    problems.push(problem(Some(name), format!("`{function}`'s parameter `{name}` is the change it observes, which the call gives: leave it out of `with`")));
                }
                values.push(Value::Change);
                continue;
            }
            let Some(value) = with.get(name) else {
                problems.push(problem(Some(name), format!("`{function}` needs its parameter `{name}`, of type {}", parameter.ty)));
                continue;
            };
            match value_of(&parameter.ty, value, object) {
                Ok(value) => values.push(value),
                Err(message) => problems.push(problem(Some(name), format!("parameter `{name}` of `{function}`: {message}"))),
            }
        }
        if !problems.is_empty() {
            return Err(problems);
        }
        let module_index = self.modules.iter().position(|m| m.name == module_name).expect("found above");
        let function_index = module.signatures.iter().position(|s| s.name == function_name).expect("found above");
        Ok(Binding { module: module_index, function: function_index, name: function.to_string(), values })
    }
}

/// A problem with a hook's function or its parameters.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BindProblem {
    /// The parameter it is about, if any.
    pub parameter: Option<String>,
    pub message: String,
}

fn value_of(ty: &Type, value: &serde_json::Value, object: &dyn Fn(&str) -> Option<u32>) -> Result<Value, String> {
    use serde_json::Value as Json;
    match (ty, value) {
        (Type::Int, Json::Number(number)) => number.as_i64().map(Value::Int).ok_or_else(|| format!("{number} isn't a whole number")),
        (Type::Float, Json::Number(number)) => number.as_f64().filter(|f| f.is_finite()).map(Value::Float).ok_or_else(|| format!("{number} isn't a number")),
        (Type::Length | Type::Speed | Type::Share | Type::Angle, Json::Number(number)) => {
            number.as_f64().filter(|f| f.is_finite()).map(Value::Float).ok_or_else(|| format!("{number} isn't a number"))
        }
        (Type::Bool, Json::Bool(b)) => Ok(Value::Int(*b as i64)),
        (Type::Time, Json::String(text)) => crabsim::time::parse_time(text).map(|time| Value::Int(time.as_millis() as i64)).ok_or_else(|| format!("`{text}` isn't a time, such as `300s`, `5min`, `1:30` or `2d 06:00:00`")),
        (Type::Object(_), Json::String(name)) => object(name).map(|id| Value::Int(id as i64)).ok_or_else(|| format!("there is no instance `{name}`")),
        (Type::String, Json::String(text)) => Ok(Value::Text(text.clone())),
        (ty, other) => Err(format!("{other} isn't {}", match ty {
            Type::Int => "a whole number",
            Type::Float => "a number",
            Type::Bool => "true or false",
            Type::Time => "a time as text, such as \"300s\" or \"1:30\"",
            Type::Object(_) => "an instance's name",
            Type::String => "text",
            Type::Length => "a length in metres",
            Type::Speed => "a speed in metres a second",
            Type::Share => "a share, 1 being the whole",
            Type::Angle => "an angle in degrees",
            _ => "a value a parameter can have",
        })),
    }
}

/// A hook's function with its parameter values, checked against its module.
#[derive(Debug, Clone, PartialEq)]
pub struct Binding {
    module: usize,
    function: usize,
    /// `<module>.<function>`, as the model names it.
    name: String,
    values: Vec<Value>,
}

impl Binding {
    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn values(&self) -> &[Value] {
        &self.values
    }
}

/// A line code logged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogLine {
    pub time: SimTime,
    /// The object whose hook logged it, if any.
    pub object: Option<String>,
    /// `<module>.<function>`.
    pub function: String,
    /// The SHA-256 of the module that logged it, so the line names exactly the code that ran.
    pub module_hash: String,
    pub message: String,
}

impl std::fmt::Display for LogLine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}  {}  {}: {}", crabsim::time::format_time_exact(self.time), self.object.as_deref().unwrap_or("-"), self.function, self.message)
    }
}

/// Where log lines go.
pub type LogSink = Arc<dyn Fn(&LogLine) + Send + Sync>;

/// How code runs.
#[derive(Clone)]
pub struct Options {
    /// The fuel each call may burn, in WebAssembly instructions.
    pub fuel_per_call: u64,
    /// The memory each module's instance may take, in bytes.
    pub memory_limit: usize,
    /// Where log lines go. Nowhere by default.
    pub log: Option<LogSink>,
    /// The MU class of each MU kind, by its id, for code reading an MU's class.
    pub mu_classes: Vec<String>,
    /// The name of each attribute, an MU class's or an object's own, by its `AttributeId`
    /// (ADR 0036, ADR 0044), for code naming one.
    pub attributes: Vec<String>,
    /// How many log lines each run keeps for `Code::take_log`, counting those beyond. None by
    /// default.
    pub keep_log: usize,
}

impl Default for Options {
    fn default() -> Options {
        Options { fuel_per_call: DEFAULT_FUEL_PER_CALL, memory_limit: DEFAULT_MEMORY_LIMIT, log: None, mu_classes: Vec::new(), attributes: Vec::new(), keep_log: 0 }
    }
}

impl std::fmt::Debug for Options {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Options").field("fuel_per_call", &self.fuel_per_call).field("memory_limit", &self.memory_limit).field("log", &self.log.is_some()).field("keep_log", &self.keep_log).finish()
    }
}

/// The log lines a run kept, and how many more it didn't (`Options::keep_log`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct KeptLog {
    pub lines: Vec<LogLine>,
    pub dropped: u64,
}

/// How a hook function's calls went at one object: how many, the fuel they burnt (WebAssembly
/// instructions, the same on every machine, none natively) and the wall time they took, the
/// actions they made through crabsim included. The wall time is worked out from every
/// `TIMED_EVERY`th call, the first included: reading the clock around every call made a call
/// that does little about 20% slower.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CallFigures {
    pub calls: u64,
    pub fuel: u64,
    pub wall: Duration,
}

/// One call in this many is timed.
pub const TIMED_EVERY: u64 = 16;

/// The calls timed so far and the wall time they took.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Timed {
    figures: CallFigures,
    timed: u64,
}

impl Timed {
    fn figures(&self) -> CallFigures {
        let mut figures = self.figures;
        if self.timed > 0 {
            figures.wall = figures.wall.mul_f64(figures.calls as f64 / self.timed as f64);
        }
        figures
    }
}

/// A hook function's figures at one object, or at none for the model's hooks and timers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FunctionFigures {
    /// `<module>.<function>`.
    pub function: String,
    pub object: Option<u32>,
    pub figures: CallFigures,
}

/// What every copy of a run's code shares: the library, the bound functions and the model.
#[derive(Clone)]
pub(crate) struct Shared {
    library: Arc<Library>,
    /// By `HookFunction`.
    bindings: Vec<Binding>,
    names: Vec<String>,
    by_name: HashMap<String, u32>,
    kinds: Vec<ObjectKind>,
    successors: Vec<Vec<u32>>,
    predecessors: Vec<Vec<u32>>,
    options: Options,
}

/// The code of a run: the engine's `Hooks`, whose `HookFunction` is a binding's place in the list
/// it was made with.
pub struct Code {
    shared: Arc<Shared>,
    /// One per module in the library, made the first time one of its functions is bound.
    instances: Vec<Option<Instance>>,
    /// Each object's random numbers for code, made the first time code asks.
    random: Vec<Option<u64>>,
    /// By `HookFunction`, then by the call's object id plus one, 0 for none: fixed in size, so
    /// they stay flat over a long run. A function's list is made at its first call.
    figures: Vec<Vec<Timed>>,
    kept: KeptLog,
    /// The fuel and wall time of the latest call, while a debugger times every call.
    last: Option<LastCall>,
    /// What stops the code at lines, for the run's own code only: its copies never stop.
    debugging: Option<Arc<debug::Debugging>>,
}

/// The latest call's fuel and wall time, for a debugger (spec issue 156, PR 3c).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LastCall {
    pub fuel: u64,
    pub wall: std::time::Duration,
}

enum Instance {
    Wasm(wasm::Instance),
    Native(native::Instance),
}

impl Instance {
    fn new(module: &Module, options: &Options) -> Result<Instance, String> {
        Ok(match &module.kind {
            ModuleKind::Wasm(compiled, _) => Instance::Wasm(wasm::Instance::new(compiled.clone(), options)?),
            ModuleKind::Native(functions) => Instance::Native(native::Instance::new(functions.clone())),
        })
    }

    fn duplicate(&self) -> Instance {
        match self {
            Instance::Wasm(instance) => Instance::Wasm(instance.duplicate()),
            Instance::Native(instance) => Instance::Native(instance.duplicate()),
        }
    }
}

impl Code {
    /// The code for runs of `description`, its hooks numbered by their place in `bindings`.
    /// Instantiates every module a binding names, so a module that can't run is found now.
    pub fn new(library: Arc<Library>, bindings: Vec<Binding>, description: &ModelDescription, options: Options) -> Result<Code, String> {
        let count = description.object_count();
        let names: Vec<String> = (0..count).map(|id| description.name(id).unwrap_or_default().to_string()).collect();
        let by_name = names.iter().enumerate().map(|(id, name)| (name.clone(), id as u32)).collect();
        let kinds = (0..count).map(|id| description.kind(id)).collect();
        let successors: Vec<Vec<u32>> = (0..count).map(|id| description.successors(id).to_vec()).collect();
        let mut predecessors = vec![Vec::new(); count as usize];
        for (from, list) in successors.iter().enumerate() {
            for &to in list {
                predecessors[to as usize].push(from as u32);
            }
        }
        let mut instances: Vec<Option<Instance>> = library.modules.iter().map(|_| None).collect();
        for binding in &bindings {
            if instances[binding.module].is_none() {
                instances[binding.module] = Some(Instance::new(&library.modules[binding.module], &options)?);
            }
        }
        let shared = Shared { library, bindings, names, by_name, kinds, successors, predecessors, options };
        let figures = vec![Vec::new(); shared.bindings.len()];
        Ok(Code { shared: Arc::new(shared), instances, random: vec![None; count as usize], figures, kept: KeptLog::default(), last: None, debugging: None })
    }

    /// How each hook function's calls went at each object, in the order of the functions and
    /// then the objects, the model's own hooks and timers first.
    pub fn performance(&self) -> Vec<FunctionFigures> {
        let mut found = Vec::new();
        for (binding, by_object) in self.shared.bindings.iter().zip(&self.figures) {
            for (at, figures) in by_object.iter().enumerate().filter(|(_, timed)| timed.figures.calls > 0) {
                found.push(FunctionFigures { function: binding.name.clone(), object: at.checked_sub(1).map(|id| id as u32), figures: figures.figures() });
            }
        }
        found
    }

    /// Binds one more function, for a debugger calling it at a stop rather than the model's own
    /// (spec issue 156, PR 3c): its `HookFunction`, which only this copy of the code knows.
    pub fn bind_more(&mut self, binding: Binding) -> Result<crabsim::HookFunction, String> {
        let mut shared = (*self.shared).clone();
        if self.instances[binding.module].is_none() {
            self.instances[binding.module] = Some(Instance::new(&shared.library.modules[binding.module], &shared.options)?);
        }
        shared.bindings.push(binding);
        self.figures.push(Vec::new());
        self.shared = Arc::new(shared);
        Ok((self.shared.bindings.len() - 1) as crabsim::HookFunction)
    }

    /// Stops this code at lines as `debugging` says (spec issue 156, PR 3c-2): the code of a
    /// library made by `Library::for_debugging`. Copies of it, made for checkpoints or by
    /// `clone_hooks`, don't stop.
    pub fn debug_with(&mut self, debugging: Arc<debug::Debugging>) {
        self.attach_debugging(&debugging);
        self.debugging = Some(debugging);
    }

    fn attach_debugging(&mut self, debugging: &Arc<debug::Debugging>) {
        for (module, instance) in self.shared.library.modules.iter().zip(&mut self.instances) {
            if let Some(Instance::Wasm(instance)) = instance {
                instance.debug_with(debugging, &module.name);
            }
        }
    }

    /// The library the code's modules come from.
    pub fn library(&self) -> &Library {
        &self.shared.library
    }

    /// Times every call from now on, giving each one's fuel and wall time as `last_call`.
    pub fn time_every_call(&mut self) {
        self.last.get_or_insert_with(LastCall::default);
    }

    /// The latest call's fuel and wall time, once `time_every_call` was asked for.
    pub fn last_call(&self) -> Option<LastCall> {
        self.last
    }

    /// Takes the log lines kept since last taken (`Options::keep_log`).
    pub fn take_log(&mut self) -> KeptLog {
        std::mem::take(&mut self.kept)
    }

    /// The modules the code uses, with their hashes.
    pub fn modules(&self) -> impl Iterator<Item = &Module> {
        self.shared.library.modules.iter().zip(&self.instances).filter(|(_, instance)| instance.is_some()).map(|(module, _)| module)
    }
}

/// How a call is passed to a module: its kind, with the trigger point in the second byte, the
/// object, the MU and one more number (`docs/design/code-interface.md`).
pub(crate) fn encode(call: &HookCall) -> (i32, i32, i32, i32) {
    let point = |at: TriggerPoint| match at {
        TriggerPoint::Front => 1 << 8,
        TriggerPoint::BookingPoint => 2 << 8,
        TriggerPoint::Rear => 3 << 8,
    };
    match &call.kind {
        CallKind::Entry { object, mu, at } => (abi::ENTRY | point(*at), *object as i32, mu.id as i32, -1),
        CallKind::Exit { object, mu, at, to } => (abi::EXIT | point(*at), *object as i32, mu.id as i32, *to as i32),
        CallKind::Distribution { object, mu } => (abi::DISTRIBUTION, *object as i32, mu.id as i32, -1),
        CallKind::ProcessTime { object, mu } => (abi::ASKED_PROCESS_TIME, *object as i32, mu.id as i32, -1),
        CallKind::Timer { data } => (abi::TIMER, -1, -1, *data as i32),
        CallKind::Changed { object, mu, attribute, .. } => {
            let attribute = match attribute {
                Observed::State => abi::STATE,
                Observed::Is(state) => abi::IS | (host::state_name_code(*state) << 8),
                Observed::Mus => abi::MUS,
                Observed::ProcessTime => abi::PROCESS_TIME,
                Observed::Attribute(attribute) => abi::ATTRIBUTE | (i32::from(*attribute) << 8),
            };
            (abi::CHANGED | (attribute << 8), *object as i32, mu.as_ref().map_or(-1, |mu| mu.id as i32), -1)
        }
        CallKind::Lifecycle(moment) => (
            match moment {
                Lifecycle::BeforeInit => abi::BEFORE_INIT,
                Lifecycle::AfterInit => abi::AFTER_INIT,
                Lifecycle::BeforeReset => abi::BEFORE_RESET,
                Lifecycle::AfterReset => abi::AFTER_RESET,
            },
            -1,
            -1,
            -1,
        ),
    }
}

/// The numbers of the interface, shared with the guest crate's copy of them.
pub mod abi {
    pub const ENTRY: i32 = 0;
    pub const EXIT: i32 = 1;
    pub const DISTRIBUTION: i32 = 2;
    pub const TIMER: i32 = 3;
    pub const BEFORE_INIT: i32 = 4;
    pub const AFTER_INIT: i32 = 5;
    pub const BEFORE_RESET: i32 = 6;
    pub const AFTER_RESET: i32 = 7;
    /// An observed attribute changed (ADR 0038 as amended, addition 2): which, from the second
    /// byte, `STATE`, `IS` with the state's code (`object_state`'s numbers) above it, `MUS`,
    /// `PROCESS_TIME` or `ATTRIBUTE` with the attribute's id above it. The old and new value are
    /// read during the call (`change_int`, `change_float`, `change_text`).
    pub const CHANGED: i32 = 8;
    pub const STATE: i32 = 0;
    pub const MUS: i32 = 1;
    pub const PROCESS_TIME: i32 = 2;
    pub const ATTRIBUTE: i32 = 3;
    pub const IS: i32 = 4;
    /// How long is the MU worked on (addition 3)? Answered with a `Time` given back (`give_int`).
    pub const ASKED_PROCESS_TIME: i32 = 9;
    /// A distribution's answers below 0.
    pub const DEFAULT: i32 = -1;
    pub const HOLD: i32 = -2;
}

impl Hooks for Code {
    fn call(&mut self, call: &HookCall, run: &mut HookRun<'_>) -> Result<Option<Decision>, HookError> {
        let shared = self.shared.clone();
        let binding = &shared.bindings[call.function as usize];
        let args = encode(call);
        let objects = self.random.len();
        let mut host = Host::new(run, &shared, binding, call, &mut self.random, &mut self.kept);
        let instance = self.instances[binding.module].as_mut().expect("every bound module has an instance");
        let by_object = &mut self.figures[call.function as usize];
        if by_object.is_empty() {
            *by_object = vec![Timed::default(); objects + 1];
        }
        let at = match &call.kind {
            CallKind::Entry { object, .. } | CallKind::Exit { object, .. } | CallKind::Distribution { object, .. } | CallKind::ProcessTime { object, .. } | CallKind::Changed { object, .. } => *object as usize + 1,
            CallKind::Timer { .. } | CallKind::Lifecycle(_) => 0,
        };
        let timing = by_object[at].figures.calls.is_multiple_of(TIMED_EVERY) || self.last.is_some();
        let started = timing.then(Instant::now);
        let (answer, fuel) = match instance {
            Instance::Wasm(instance) => instance.call(binding.function, &mut host, args),
            Instance::Native(instance) => (instance.call(binding.function, &mut host, args), 0),
        };
        let given = host.given();
        let timed = &mut self.figures[call.function as usize][at];
        if let Some(started) = started {
            timed.figures.wall += started.elapsed();
            timed.timed += 1;
        }
        timed.figures.calls += 1;
        timed.figures.fuel += fuel;
        if let Some(last) = &mut self.last {
            *last = LastCall { fuel, wall: started.map(|started| started.elapsed()).unwrap_or_default() };
        }
        // A step that didn't stop in the call stops the run before the next one.
        if self.debugging.as_ref().is_some_and(|debugging| debugging.end_step()) {
            run.stop_at_next_call();
        }
        let answer = answer.map_err(|message| HookError(format!("{}: {message}", binding.name)))?;
        match call.kind {
            CallKind::Distribution { .. } if given.is_some() => return Err(HookError(format!("{}: it gave back a value, and a distribution needs an Answer", binding.name))),
            CallKind::Distribution { .. } => {}
            // A time is a whole number of milliseconds. A function that gives none is of the wrong
            // type for a process time, which must not pass for the Station's own.
            CallKind::ProcessTime { .. } => {
                return match given {
                    Some(Given::Int(millis)) => u64::try_from(millis)
                        .map(|millis| Some(Decision::Time(SimTime::from_millis(millis))))
                        .map_err(|_| HookError(format!("{}: a process time can't be negative: {millis} ms", binding.name))),
                    Some(Given::Float(_)) | None => Err(HookError(format!("{}: it gave back no Time, which a process time needs", binding.name))),
                };
            }
            _ => return Ok(None),
        }
        match answer {
            abi::DEFAULT => Ok(Some(Decision::Default)),
            abi::HOLD => Ok(Some(Decision::Hold)),
            successor if successor >= 0 => Ok(Some(Decision::Successor(successor as u32))),
            other => Err(HookError(format!("{}: it answered {other}, which is no successor, hold or default", binding.name))),
        }
    }

    fn function_name(&self, function: crabsim::HookFunction) -> Option<String> {
        self.shared.bindings.get(function as usize).map(|binding| binding.name.clone())
    }

    fn figures(&self) -> Vec<crabsim::hooks::HookFigures> {
        self.performance()
            .into_iter()
            .map(|found| crabsim::hooks::HookFigures { function: found.function, object: found.object, calls: found.figures.calls, fuel: found.figures.fuel, wall: found.figures.wall })
            .collect()
    }

    fn clear(&mut self) {
        for (module, instance) in self.shared.library.modules.iter().zip(&mut self.instances) {
            if instance.is_some() {
                *instance = Some(Instance::new(module, &self.shared.options).expect("a module that was instantiated once is instantiated again"));
            }
        }
        if let Some(debugging) = self.debugging.clone() {
            self.attach_debugging(&debugging);
        }
        self.random.iter_mut().for_each(|random| *random = None);
        // A run after Reset is measured afresh. Its log lines stay until taken, the hook's before
        // Reset among them.
        self.figures.iter_mut().for_each(Vec::clear);
    }

    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn as_any_mut(&mut self) -> Option<&mut dyn std::any::Any> {
        Some(self)
    }

    fn clone_hooks(&self) -> Box<dyn Hooks> {
        Box::new(Code {
            shared: self.shared.clone(),
            instances: self.instances.iter().map(|instance| instance.as_ref().map(Instance::duplicate)).collect(),
            random: self.random.clone(),
            figures: self.figures.clone(),
            kept: self.kept.clone(),
            last: self.last,
            debugging: None,
        })
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(bytes).iter().map(|byte| format!("{byte:02x}")).collect()
}

/// For crabsim's own tests: building code modules from their sources.
#[doc(hidden)]
pub mod testing {
    use std::path::{Path, PathBuf};

    /// The repository's root, where `code-examples` is.
    pub fn repository() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("..")
    }

    /// Builds a module crate for WebAssembly, into a target folder of its own, and gives the path
    /// of its `.wasm`. Cargo's lock on that folder keeps test binaries from building at once.
    pub fn build(crate_dir: &Path, name: &str) -> PathBuf {
        build_profile(crate_dir, name, false)
    }

    /// Builds a module crate as `build` does, unoptimised and with debug information when `debug`,
    /// as crabsim builds one to stop at its lines (spec issue 156, PR 3c-2).
    pub fn build_profile(crate_dir: &Path, name: &str, debug: bool) -> PathBuf {
        let target_dir = repository().join("target/wasm-modules");
        let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_string());
        let status = std::process::Command::new(cargo)
            .args(["build", if debug { "--profile=dev" } else { "--release" }, "--target", "wasm32-unknown-unknown", "--quiet", "--target-dir"])
            .arg(&target_dir)
            .env("CARGO_PROFILE_DEV_DEBUG", "true")
            .env("CARGO_PROFILE_DEV_OVERFLOW_CHECKS", "false")
            .env("CARGO_PROFILE_DEV_DEBUG_ASSERTIONS", "false")
            .env("CARGO_PROFILE_DEV_INCREMENTAL", "false")
            .arg("--manifest-path")
            .arg(crate_dir.join("Cargo.toml"))
            .env_remove("RUSTFLAGS")
            .env_remove("CARGO_ENCODED_RUSTFLAGS")
            .status()
            .expect("cargo runs");
        assert!(status.success(), "{name} builds for wasm32-unknown-unknown");
        target_dir.join(format!("wasm32-unknown-unknown/{}/{name}.wasm", if debug { "debug" } else { "release" }))
    }

    /// The example module `routing`, built from `code-examples/routing`.
    pub fn routing() -> PathBuf {
        static BUILT: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
        BUILT.get_or_init(|| build(&repository().join("code-examples/routing"), "routing")).clone()
    }

    /// The example module `routing`, built with debug information.
    pub fn routing_debug() -> PathBuf {
        static BUILT: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
        BUILT.get_or_init(|| build_profile(&repository().join("code-examples/routing"), "routing", true)).clone()
    }
}
