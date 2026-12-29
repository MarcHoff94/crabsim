//! WebAssembly modules, run by wasmtime: compiling and checking them, the sandbox (fuel, a memory
//! cap, nothing imported but crabsim's own functions), and copying an instance for a checkpoint.

use crate::debug::Debugging;
use crate::host::Host;
use crate::lines::LineInfo;
use crate::host::{refusal_kind, NONE_FOUND, REFUSED};
use crate::terms::{CodeTerm, TERM_SIZE};
use crate::{Options, Signature, INTERFACE_ADDITION, INTERFACE_VERSION};
use std::sync::Arc;
use wasmtime::{AsContextMut, Caller, Config, DebugEvent, DebugHandler, Engine, Extern, InstancePre, Linker, Memory, ModulePC, Mutability, Store, StoreContextMut, Trap, TypedFunc};

/// The import module's name.
const IMPORTS: &str = "crabsim";
/// Every function crabsim offers a module.
const IMPORT_NAMES: [&str; 85] = [
    "now", "object_count", "object_kind", "object_name", "find_object", "successor_count", "successor", "predecessor_count", "predecessor", "process_time",
    "object_state", "mus_held", "content", "statistic", "mu_kind", "mu_class_name", "mu_location", "mu_left_source", "param_int", "param_float", "param_text", "change_int", "change_float", "change_text",
    "random", "move_mu", "place_mu", "set_process_time", "set_work_time", "pause", "stop", "call_at", "refusal", "log", "fail",
    "find_attribute", "mu_value", "set_mu_value", "load_count", "load_mu", "load_onto", "unload_to",
    "object_value", "set_object_value", "text", "text_value", "give_int", "give_float",
    "table_of", "table_rows", "table_columns", "column_named", "column_of_object", "column_of_class", "column_of_mu", "row_of", "row_named", "row_of_mu", "cell", "read_column", "read_row",
    "set_cell", "append_row", "delete_row", "restore_table", "find_class", "class_name", "class_of_mu", "class_of_object",
    "find_row", "count_rows", "find_rows", "found_rows", "column_figure", "insert_rows", "copy_rows", "delete_rows", "delete_range", "clear_table", "sort_table", "take_row",
    "current_order", "refusal_kind", "read_csv", "write_csv",
];
/// The custom section holding the functions a module declares, a line each, every line beginning
/// with the interface version it was built against: `1.6|every_nth(n:Int,left:Object)->Answer`.
const FUNCTIONS_SECTION: &str = "crabsim-functions";
/// What a hook function's export is called: this, then the function's name.
pub(crate) const EXPORT_PREFIX: &str = "crabsim:";

/// The text of the module's `FUNCTIONS_SECTION`, read from its bytes without compiling it.
fn declared_text(bytes: &[u8]) -> Result<String, String> {
    let mut declared = String::new();
    for payload in wasmparser::Parser::new(0).parse_all(bytes) {
        match payload.map_err(|error| format!("isn't a WebAssembly module: {error}"))? {
            wasmparser::Payload::Version { encoding: wasmparser::Encoding::Component, .. } => return Err("is a WebAssembly component".to_string()),
            wasmparser::Payload::CustomSection(section) if section.name() == FUNCTIONS_SECTION => declared.push_str(&String::from_utf8_lossy(section.data())),
            _ => {}
        }
    }
    Ok(declared)
}

/// The functions a module declares, read from its bytes without compiling it.
pub(crate) fn declared(bytes: &[u8]) -> Result<Vec<Signature>, String> {
    read_declared(&declared_text(bytes)?).map(|(signatures, _)| signatures)
}

/// Reads the text of `FUNCTIONS_SECTION`: the functions by name, and the interface's additions the
/// module was built with.
fn read_declared(declared: &str) -> Result<(Vec<Signature>, u32), String> {
    let mut signatures: Vec<Signature> = Vec::new();
    let mut addition = INTERFACE_ADDITION;
    for line in declared.lines().map(str::trim).filter(|line| !line.is_empty()) {
        let (version, text) = line.split_once('|').ok_or_else(|| format!("declares `{line}` without an interface version"))?;
        // `1` or, with additions since, `1.<addition>`: a module keeps working as crabsim adds.
        let Some(minor) = addition_in(version).filter(|&minor| minor <= INTERFACE_ADDITION) else {
            return Err(format!("was built against crabsim's interface version {}, and this crabsim offers version {INTERFACE_VERSION}.{INTERFACE_ADDITION}: build it again against this crabsim's crabsim-guest", version.trim()));
        };
        addition = addition.min(minor);
        let signature = Signature::parse(text)?;
        if signatures.iter().any(|other| other.name == signature.name) {
            return Err(format!("declares the function `{}` twice", signature.name));
        }
        signatures.push(signature);
    }
    // The linker puts the declarations in an order of its own, so they are kept by name.
    signatures.sort_by(|a, b| a.name.cmp(&b.name));
    Ok((signatures, addition))
}

/// The engine and crabsim's imports, made once for every module a library loads.
pub(crate) struct Runtime {
    engine: Engine,
    linker: Linker<StoreData>,
    /// Whether its modules can stop at lines (spec issue 156, PR 3c-2).
    debug: bool,
}

/// A module compiled and checked, ready to be instantiated for each run.
pub(crate) struct Compiled {
    engine: Engine,
    pre: InstancePre<StoreData>,
    pub(crate) signatures: Vec<Signature>,
    /// The interface's additions it was built with (`INTERFACE_ADDITION`).
    pub(crate) addition: u32,
    /// The mutable globals it exports, which a checkpoint copies with its memory.
    mutable_globals: Vec<String>,
    has_initialize: bool,
    module: wasmtime::Module,
    /// Its debug information, when its runtime debugs and it has some.
    pub(crate) lines: Option<Arc<LineInfo>>,
}

/// What a module's store holds: the call in progress, and what went wrong in it.
pub(crate) struct StoreData {
    /// The `Host` of the call in progress, null between calls. Only the imports read it, and they
    /// run only inside `Instance::call`, which sets it for exactly that call.
    host: *mut (),
    memory_limit: usize,
    /// Whether the memory cap refused the module more memory.
    refused_memory: bool,
    /// What the code said when it panicked.
    failed: Option<String>,
    memory: Option<Memory>,
    /// The breakpoints set in the store, while it is debugged.
    debug: Option<StoreDebug>,
    /// Whether a debugger ended the call in progress.
    aborted: bool,
}

/// The breakpoints a debugged store has set, as of which of `Debugging`'s generations.
#[derive(Default)]
struct StoreDebug {
    generation: Option<u64>,
    installed: Vec<u32>,
    stepping: bool,
}

// SAFETY: `host` is null except during `Instance::call`, which holds `&mut Instance` and so the
// store, on one thread, for the whole call; nothing reads it anywhere else.
unsafe impl Send for StoreData {}
unsafe impl Sync for StoreData {}

impl wasmtime::ResourceLimiter for StoreData {
    fn memory_growing(&mut self, _current: usize, desired: usize, _maximum: Option<usize>) -> wasmtime::Result<bool> {
        if desired > self.memory_limit {
            self.refused_memory = true;
            return Ok(false);
        }
        Ok(true)
    }

    fn table_growing(&mut self, _current: usize, desired: usize, _maximum: Option<usize>) -> wasmtime::Result<bool> {
        Ok(desired <= 1 << 20)
    }
}

/// The host of the call in progress.
///
/// # Safety
/// Only from an import, which runs inside `Instance::call` while `host` points at its `Host`.
unsafe fn host<'c>(caller: &Caller<'_, StoreData>) -> &'c mut Host<'c, 'c> {
    let host = caller.data().host;
    assert!(!host.is_null(), "crabsim's imports run only during a call");
    // SAFETY: the caller's guarantee; `Host`'s lifetimes are those of the call, which outlives
    // every import it makes.
    unsafe { &mut *(host as *mut Host<'c, 'c>) }
}

fn memory(caller: &mut Caller<'_, StoreData>) -> wasmtime::Result<Memory> {
    match caller.get_export("memory") {
        Some(Extern::Memory(memory)) => Ok(memory),
        _ => Err(wasmtime::Error::msg("the module exports no memory")),
    }
}

fn read_text(caller: &mut Caller<'_, StoreData>, ptr: i32, len: i32) -> wasmtime::Result<String> {
    let memory = memory(caller)?;
    let (start, len) = (ptr as u32 as usize, len as u32 as usize);
    let bytes = memory.data(&caller).get(start..start + len).ok_or_else(|| wasmtime::Error::msg("text outside the module's memory"))?;
    Ok(String::from_utf8_lossy(bytes).into_owned())
}

/// Writes as much of `text` as fits in `cap` bytes at `ptr` and returns its whole length, so the
/// code can ask again with more room.
fn write_text(caller: &mut Caller<'_, StoreData>, ptr: i32, cap: i32, text: &str) -> wasmtime::Result<i32> {
    let memory = memory(caller)?;
    let (start, cap) = (ptr as u32 as usize, cap as u32 as usize);
    let n = text.len().min(cap);
    let target = memory.data_mut(&mut *caller).get_mut(start..start + n).ok_or_else(|| wasmtime::Error::msg("room outside the module's memory"))?;
    target.copy_from_slice(&text.as_bytes()[..n]);
    Ok(text.len() as i32)
}

/// A place or an id as the interface gives it, -1 for none.
fn or_none(id: Option<u32>) -> i32 {
    id.map_or(-1, |id| id as i32)
}

/// Writes as many numbers as `cap` leaves room for at `ptr`, eight bytes each, and returns how
/// many there are, as `write_text` does a text's length.
fn write_numbers(caller: &mut Caller<'_, StoreData>, ptr: i32, cap: i32, numbers: impl ExactSizeIterator<Item = f64>) -> wasmtime::Result<i32> {
    let memory = memory(caller)?;
    let count = numbers.len();
    let (start, n) = (ptr as u32 as usize, count.min(cap as u32 as usize));
    let target = memory.data_mut(&mut *caller).get_mut(start..start + n * 8).ok_or_else(|| wasmtime::Error::msg("room outside the module's memory"))?;
    for (bytes, number) in target.as_chunks_mut().0.iter_mut().zip(numbers) {
        *bytes = number.to_le_bytes();
    }
    Ok(count as i32)
}

fn read_numbers(caller: &mut Caller<'_, StoreData>, ptr: i32, count: i32) -> wasmtime::Result<Vec<f64>> {
    let memory = memory(caller)?;
    let (start, count) = (ptr as u32 as usize, count as u32 as usize);
    let bytes = memory.data(&caller).get(start..start + count * 8).ok_or_else(|| wasmtime::Error::msg("numbers outside the module's memory"))?;
    Ok(bytes.as_chunks().0.iter().map(|&bytes| f64::from_le_bytes(bytes)).collect())
}

fn read_ints(caller: &mut Caller<'_, StoreData>, ptr: i32, count: i32) -> wasmtime::Result<Vec<u32>> {
    let memory = memory(caller)?;
    let (start, count) = (ptr as u32 as usize, count as u32 as usize);
    let bytes = memory.data(&caller).get(start..start + count * 4).ok_or_else(|| wasmtime::Error::msg("numbers outside the module's memory"))?;
    Ok(bytes.as_chunks().0.iter().map(|&bytes| u32::from_le_bytes(bytes)).collect())
}

/// Reads the terms at `ptr` (`terms`), their texts left where they lie in the module's memory, each
/// turned into what it is for by `of`.
fn read_terms<'m, T>(data: &'m [u8], ptr: i32, count: i32, of: impl Fn(CodeTerm<'m>) -> Option<T>) -> wasmtime::Result<Vec<T>> {
    let bytes = |ptr: i32, len: usize| data.get(ptr as u32 as usize..ptr as u32 as usize + len).ok_or_else(|| wasmtime::Error::msg("a term outside the module's memory"));
    let text = |ptr: i32, len: i32| std::str::from_utf8(bytes(ptr, len as u32 as usize)?).map_err(|_| wasmtime::Error::msg("a text that isn't UTF-8"));
    let terms = bytes(ptr, count as u32 as usize * TERM_SIZE)?.as_chunks::<TERM_SIZE>().0;
    terms.iter().map(|term| of(CodeTerm::read(term, text)?).ok_or_else(|| wasmtime::Error::msg("a term crabsim doesn't know"))).collect()
}

/// Takes the fuel that what crabsim just did with a table's rows costs, so that a loop of searches
/// ends as any other does.
fn charge(caller: &mut Caller<'_, StoreData>, host: &mut Host<'_, '_>) -> wasmtime::Result<()> {
    let (cost, left) = (host.take_fuel(), caller.get_fuel()?);
    caller.set_fuel(left.saturating_sub(cost))?;
    if cost > left { Err(Trap::OutOfFuel.into()) } else { Ok(()) }
}

impl Runtime {
    pub(crate) fn new(debug: bool) -> Result<Runtime, String> {
        let mut config = Config::new();
        config.consume_fuel(true);
        if debug {
            config.guest_debug(true);
        }
        // The same results on every machine: NaNs are made canonical and relaxed SIMD
        // deterministic.
        config.cranelift_nan_canonicalization(true);
        config.relaxed_simd_deterministic(true);
        let engine = Engine::new(&config).map_err(|error| format!("WebAssembly can't start: {error}"))?;
        let mut linker = Linker::new(&engine);
        define_imports(&mut linker).map_err(|error| format!("crabsim's imports: {error}"))?;
        Ok(Runtime { engine, linker, debug })
    }

    /// Compiles a module and checks it is a crabsim code module this crabsim can run.
    pub(crate) fn compile(&self, bytes: &[u8]) -> Result<Compiled, String> {
        let mut declared = String::new();
        let mut mutable_globals_defined = 0usize;
        for payload in wasmparser::Parser::new(0).parse_all(bytes) {
            match payload.map_err(|error| format!("isn't a WebAssembly module: {error}"))? {
                wasmparser::Payload::Version { encoding: wasmparser::Encoding::Component, .. } => {
                    return Err("is a WebAssembly component; crabsim runs plain modules (see docs/design/code-interface.md)".to_string());
                }
                wasmparser::Payload::CustomSection(section) if section.name() == FUNCTIONS_SECTION => {
                    declared.push_str(&String::from_utf8_lossy(section.data()));
                }
                wasmparser::Payload::GlobalSection(globals) => {
                    for global in globals {
                        if global.map_err(|error| error.to_string())?.ty.mutable {
                            mutable_globals_defined += 1;
                        }
                    }
                }
                _ => {}
            }
        }
        let (signatures, addition) = read_declared(&declared)?;
        if signatures.is_empty() {
            return Err("isn't a crabsim code module: it declares no hook functions (write them with crabsim-guest's `hook!`)".to_string());
        }
        let module = wasmtime::Module::new(&self.engine, bytes).map_err(|error| format!("doesn't compile: {error:#}"))?;
        for import in module.imports() {
            if import.module() != IMPORTS || !IMPORT_NAMES.contains(&import.name()) {
                return Err(format!(
                    "imports `{}::{}`, which crabsim doesn't offer: code gets no files, network, clock or randomness of its own (build it for wasm32-unknown-unknown)",
                    import.module(),
                    import.name()
                ));
            }
        }
        let mut exported_mutable = Vec::new();
        let mut has_memory = false;
        let mut has_initialize = false;
        for export in module.exports() {
            match export.ty() {
                wasmtime::ExternType::Global(global) if global.mutability() == Mutability::Var => exported_mutable.push(export.name().to_string()),
                wasmtime::ExternType::Memory(_) if export.name() == "memory" => has_memory = true,
                wasmtime::ExternType::Func(_) if export.name() == "_initialize" => has_initialize = true,
                _ => {}
            }
        }
        if !has_memory {
            return Err("exports no memory named `memory`".to_string());
        }
        // A compiler keeps its shadow stack's pointer in a global it doesn't export, which is back
        // where it began between calls. Any other state must be in memory or an exported global,
        // or a checkpoint couldn't copy it.
        if mutable_globals_defined > exported_mutable.len() + 1 {
            return Err("keeps state in globals it doesn't export, which a checkpoint couldn't copy".to_string());
        }
        for signature in &signatures {
            let name = format!("{EXPORT_PREFIX}{}", signature.name);
            match module.get_export(&name) {
                Some(wasmtime::ExternType::Func(func)) if func.params().len() == 4 && func.params().all(|p| p.is_i32()) && func.results().len() == 1 && func.results().all(|r| r.is_i32()) => {}
                Some(_) => return Err(format!("exports `{name}` with another type than crabsim calls hooks with")),
                None => return Err(format!("declares the function `{}` but exports no `{name}`", signature.name)),
            }
        }
        let pre = self.linker.instantiate_pre(&module).map_err(|error| format!("can't be instantiated: {error:#}"))?;
        let lines = if self.debug { LineInfo::read(bytes, &format!("{EXPORT_PREFIX}{}", signatures[0].name)).map(Arc::new) } else { None };
        Ok(Compiled { engine: self.engine.clone(), pre, signatures, addition, mutable_globals: exported_mutable, has_initialize, module, lines })
    }
}

/// The additions in a declared interface version, `1.<addition>` or `1` for none, or `None` for
/// another version than this crabsim's.
fn addition_in(version: &str) -> Option<u32> {
    let (major, minor) = version.trim().split_once('.').unwrap_or((version.trim(), "0"));
    (major == INTERFACE_VERSION.to_string()).then(|| minor.parse().ok()).flatten()
}

/// The interface's additions the module in `bytes` was built with, as `Compiled::addition`, read
/// from what it declares alone, without compiling it.
pub(crate) fn addition_of(bytes: &[u8]) -> Option<u32> {
    let declared = declared_text(bytes).ok()?;
    let lines = declared.lines().map(str::trim).filter(|line| !line.is_empty());
    lines.map(|line| addition_in(line.split_once('|')?.0)).collect::<Option<Vec<u32>>>()?.into_iter().min()
}

/// A module's instance for one run, its memory kept between calls.
pub(crate) struct Instance {
    compiled: Arc<Compiled>,
    store: Store<StoreData>,
    memory: Memory,
    /// The mutable globals it exports, in the order of `Compiled::mutable_globals`.
    globals: Vec<wasmtime::Global>,
    /// Their values after the last call, which a copy is given, since reading one needs the
    /// store mutably.
    global_values: Vec<wasmtime::Val>,
    functions: Vec<TypedFunc<(i32, i32, i32, i32), i32>>,
    fuel: u64,
    /// The debugger's handler, while the run's own instance is debugged.
    handler: Option<Handler>,
}

impl Instance {
    pub(crate) fn new(compiled: Arc<Compiled>, options: &Options) -> Result<Instance, String> {
        let data = StoreData { host: std::ptr::null_mut(), memory_limit: options.memory_limit, refused_memory: false, failed: None, memory: None, debug: None, aborted: false };
        let mut store = Store::new(&compiled.engine, data);
        store.limiter(|data| data);
        store.set_fuel(options.fuel_per_call).map_err(|error| error.to_string())?;
        let instance = compiled.pre.instantiate(&mut store).map_err(|error| format!("can't be instantiated: {error:#}"))?;
        let memory = instance.get_memory(&mut store, "memory").ok_or("exports no memory")?;
        store.data_mut().memory = Some(memory);
        let functions = compiled
            .signatures
            .iter()
            .map(|signature| instance.get_typed_func(&mut store, &format!("{EXPORT_PREFIX}{}", signature.name)).map_err(|error| error.to_string()))
            .collect::<Result<_, _>>()?;
        let globals: Vec<wasmtime::Global> = compiled
            .mutable_globals
            .iter()
            .map(|name| instance.get_global(&mut store, name).ok_or_else(|| format!("exports no global `{name}`")))
            .collect::<Result<_, _>>()?;
        if compiled.has_initialize {
            let initialize = instance.get_typed_func::<(), ()>(&mut store, "_initialize").map_err(|error| error.to_string())?;
            initialize.call(&mut store, ()).map_err(|error| format!("its `_initialize` failed: {error:#}"))?;
        }
        let global_values = globals.iter().map(|global| global.get(&mut store)).collect();
        Ok(Instance { compiled, store, memory, globals, global_values, functions, fuel: options.fuel_per_call, handler: None })
    }

    /// Lets `debugging` stop this instance's calls at lines, if its module has debug information.
    pub(crate) fn debug_with(&mut self, debugging: &Arc<Debugging>, module: &str) {
        let Some(lines) = self.compiled.lines.clone() else { return };
        let handler = Handler(Arc::new(HandlerState { debugging: debugging.clone(), lines, module: self.compiled.module.clone(), name: module.to_string() }));
        self.store.set_debug_handler(handler.clone());
        self.store.data_mut().debug = Some(StoreDebug::default());
        self.handler = Some(handler);
    }

    /// A copy that continues exactly as this one would: a fresh instance given this one's memory
    /// and exported globals. Between calls that is all the state a module has.
    pub(crate) fn duplicate(&self) -> Instance {
        let options = Options { fuel_per_call: self.fuel, memory_limit: self.store.data().memory_limit, ..Options::default() };
        let mut copy = Instance::new(self.compiled.clone(), &options).expect("a module that was instantiated once is instantiated again");
        let pages = self.memory.size(&self.store);
        let fresh_pages = copy.memory.size(&copy.store);
        if pages > fresh_pages {
            copy.memory.grow(&mut copy.store, pages - fresh_pages).expect("the memory a module had fits its cap");
        }
        copy.memory.data_mut(&mut copy.store).copy_from_slice(self.memory.data(&self.store));
        for (value, copied) in self.global_values.iter().zip(&copy.globals) {
            copied.set(&mut copy.store, *value).expect("the same global takes the same value");
        }
        copy.global_values = self.global_values.clone();
        copy
    }

    /// Calls a hook function with the call passed as four numbers, and returns its answer and the
    /// fuel it burnt.
    pub(crate) fn call(&mut self, function: usize, host: &mut Host<'_, '_>, args: (i32, i32, i32, i32)) -> (Result<i32, String>, u64) {
        let data = self.store.data_mut();
        data.host = host as *mut Host<'_, '_> as *mut ();
        data.failed = None;
        data.refused_memory = false;
        data.aborted = false;
        if let Err(error) = self.store.set_fuel(self.fuel) {
            return (Err(error.to_string()), 0);
        }
        let outcome = match &self.handler {
            Some(handler) => {
                handler.sync(self.store.as_context_mut());
                block_on(self.functions[function].call_async(&mut self.store, args))
            }
            None => self.functions[function].call(&mut self.store, args),
        };
        let burnt = self.fuel - self.store.get_fuel().unwrap_or(0);
        for (global, value) in self.globals.iter().zip(&mut self.global_values) {
            *value = global.get(&mut self.store);
        }
        let data = self.store.data_mut();
        data.host = std::ptr::null_mut();
        let outcome = outcome.map_err(|error| {
            if data.aborted {
                "stopped by the debugger".to_string()
            } else if let Some(message) = data.failed.take() {
                format!("panicked: {message}")
            } else if error.downcast_ref::<Trap>() == Some(&Trap::OutOfFuel) {
                format!("ran out of fuel: a call may run {} instructions", self.fuel)
            } else if data.refused_memory {
                format!("ran out of memory: a module may take {} bytes", data.memory_limit)
            } else if let Some(trap) = error.downcast_ref::<Trap>() {
                format!("trapped: {trap}")
            } else {
                format!("{error:#}")
            }
        });
        (outcome, burnt)
    }
}

/// Runs a future that never waits for anything outside it, as a call of a debugged instance is:
/// its debugger's stops block the thread instead.
fn block_on<F: std::future::Future>(future: F) -> F::Output {
    let mut future = std::pin::pin!(future);
    let mut context = std::task::Context::from_waker(std::task::Waker::noop());
    loop {
        if let std::task::Poll::Ready(output) = future.as_mut().poll(&mut context) {
            return output;
        }
        std::thread::yield_now();
    }
}

/// What wasmtime calls at a breakpoint or a step of a debugged instance.
#[derive(Clone)]
pub(crate) struct Handler(Arc<HandlerState>);

pub(crate) struct HandlerState {
    debugging: Arc<Debugging>,
    lines: Arc<LineInfo>,
    module: wasmtime::Module,
    name: String,
}

impl Handler {
    /// Sets the store's breakpoints and single stepping as the debugger has them now.
    fn sync(&self, mut store: StoreContextMut<'_, StoreData>) {
        let (generation, pcs, stepping) = {
            let state = self.0.debugging.state();
            (state.generation, state.by_module.get(&self.0.name).cloned().unwrap_or_default(), state.step.is_some())
        };
        let Some(debug) = store.data_mut().debug.as_mut() else { return };
        let renew = debug.generation != Some(generation);
        if !renew && debug.stepping == stepping {
            return;
        }
        let installed = if renew { std::mem::take(&mut debug.installed) } else { Vec::new() };
        debug.stepping = stepping;
        if renew {
            debug.generation = Some(generation);
            debug.installed = pcs.clone();
        }
        let Some(mut edit) = store.edit_breakpoints() else { return };
        if renew {
            for pc in installed {
                let _ = edit.remove_breakpoint(&self.0.module, ModulePC::new(pc));
            }
            for &pc in &pcs {
                let _ = edit.add_breakpoint(&self.0.module, ModulePC::new(pc));
            }
        }
        let _ = edit.single_step(stepping);
    }

    fn breakpoint(&self, mut store: StoreContextMut<'_, StoreData>) {
        let mut frames = Vec::new();
        let mut frame = store.debug_exit_frames().next();
        while let Some(found) = frame {
            if let Ok(Some((_, pc))) = found.wasm_function_index_and_pc(&mut store) {
                frames.push((found.clone(), pc.raw()));
            }
            frame = found.parent(&mut store).ok().flatten();
        }
        let chain: Vec<u32> = frames.iter().map(|(_, pc)| *pc).collect();
        let host = store.data().host;
        // SAFETY: a breakpoint is reached only inside `Instance::call`, while `host` points at the
        // call's `Host`, as for an import.
        let host = (!host.is_null()).then(|| unsafe { &mut *(host as *mut Host<'_, '_>) });
        let object_names = host.as_ref().map(|host| host.names());
        let state = &self.0;
        let mut read = |addr: u64, file: &str, line: u32| -> Vec<String> {
            let Some((top, _)) = frames.first() else { return Vec::new() };
            let count = top.num_locals(&mut store).unwrap_or(0);
            let locals: Vec<wasmtime::Val> = (0..count).filter_map(|index| top.local(&mut store, index).ok()).collect();
            let memory = store.data().memory;
            let bytes = memory.map(|memory| memory.data(&store)).unwrap_or(&[]);
            let names = |id: u32| object_names.and_then(|names| names.get(id as usize)).cloned();
            state.lines.variables(addr, Some((file, line)), &locals, bytes, &names)
        };
        let resume = self.0.debugging.reached(&self.0.name, &self.0.lines, &chain, &mut read, host);
        if resume == Some(crate::debug::Resume::Abort) {
            store.data_mut().aborted = true;
            let _ = store.set_fuel(0);
        }
        if resume.is_some() {
            self.sync(store);
        }
    }
}

impl DebugHandler for Handler {
    type Data = StoreData;

    fn handle(&self, store: StoreContextMut<'_, StoreData>, event: DebugEvent<'_>) -> impl std::future::Future<Output = ()> + Send {
        if let DebugEvent::Breakpoint = event {
            self.breakpoint(store);
        }
        async {}
    }
}

/// crabsim's functions, which a module imports from `crabsim`: what `Host` offers, over numbers
/// and the module's memory.
fn define_imports(linker: &mut Linker<StoreData>) -> wasmtime::Result<()> {
    // Each import's body runs inside a call, so `host` is safe there.
    macro_rules! import {
        ($name:literal, |$caller:ident $(, $arg:ident : $ty:ty)*| -> $ret:ty $body:block) => {
            #[allow(unused_mut)]
            linker.func_wrap(IMPORTS, $name, |mut $caller: Caller<'_, StoreData> $(, $arg: $ty)*| -> wasmtime::Result<$ret> {
                $body
            })?;
        };
    }
    import!("now", |caller| -> i64 { Ok(unsafe { host(&caller) }.now()) });
    import!("object_count", |caller| -> i32 { Ok(unsafe { host(&caller) }.object_count() as i32) });
    import!("object_kind", |caller, o: i32| -> i32 { Ok(unsafe { host(&caller) }.object_kind(o as u32)) });
    import!("object_name", |caller, o: i32, ptr: i32, cap: i32| -> i32 {
        let host = unsafe { host(&caller) };
        match host.object_name(o as u32) {
            Some(name) => write_text(&mut caller, ptr, cap, name),
            None => Ok(-1),
        }
    });
    import!("find_object", |caller, ptr: i32, len: i32| -> i32 {
        let name = read_text(&mut caller, ptr, len)?;
        Ok(unsafe { host(&caller) }.find_object(&name).map_or(-1, |id| id as i32))
    });
    import!("successor_count", |caller, o: i32| -> i32 { Ok(unsafe { host(&caller) }.successors(o as u32).len() as i32) });
    import!("successor", |caller, o: i32, i: i32| -> i32 { Ok(unsafe { host(&caller) }.successors(o as u32).get(i as u32 as usize).map_or(-1, |&id| id as i32)) });
    import!("predecessor_count", |caller, o: i32| -> i32 { Ok(unsafe { host(&caller) }.predecessors(o as u32).len() as i32) });
    import!("predecessor", |caller, o: i32, i: i32| -> i32 { Ok(unsafe { host(&caller) }.predecessors(o as u32).get(i as u32 as usize).map_or(-1, |&id| id as i32)) });
    import!("process_time", |caller, o: i32| -> i64 { Ok(unsafe { host(&caller) }.process_time(o as u32).unwrap_or(-1)) });
    import!("object_state", |caller, o: i32| -> i32 { Ok(unsafe { host(&caller) }.object_state(o as u32)) });
    import!("mus_held", |caller, o: i32| -> i32 { Ok(unsafe { host(&caller) }.mus_held(o as u32) as i32) });
    import!("content", |caller, o: i32, i: i32| -> i64 { Ok(unsafe { host(&caller) }.content(o as u32, i as u32).map_or(-1, i64::from)) });
    import!("statistic", |caller, o: i32, which: i32| -> f64 { Ok(unsafe { host(&caller) }.statistic(o as u32, which)) });
    import!("mu_kind", |caller, mu: i32| -> i32 { Ok(unsafe { host(&caller) }.mu_kind(mu as u32).map_or(-1, |kind| kind as i32)) });
    import!("mu_class_name", |caller, kind: i32, ptr: i32, cap: i32| -> i32 {
        let host = unsafe { host(&caller) };
        match host.mu_class_name(kind as u32) {
            Some(name) => write_text(&mut caller, ptr, cap, name),
            None => Ok(-1),
        }
    });
    import!("mu_location", |caller, mu: i32| -> i32 { Ok(unsafe { host(&caller) }.mu_location(mu as u32).map_or(-1, |id| id as i32)) });
    import!("mu_left_source", |caller, mu: i32| -> i64 { Ok(unsafe { host(&caller) }.mu_left_source(mu as u32).unwrap_or(-1)) });
    import!("param_int", |caller, i: i32| -> i64 { Ok(unsafe { host(&caller) }.param_int(i as u32)) });
    import!("param_float", |caller, i: i32| -> f64 { Ok(unsafe { host(&caller) }.param_float(i as u32)) });
    import!("param_text", |caller, i: i32, ptr: i32, cap: i32| -> i32 {
        let host = unsafe { host(&caller) };
        let text = host.param_text(i as u32);
        write_text(&mut caller, ptr, cap, text)
    });
    import!("change_int", |caller, new: i32| -> i64 { Ok(unsafe { host(&caller) }.change_int(new != 0)) });
    import!("change_float", |caller, new: i32| -> f64 { Ok(unsafe { host(&caller) }.change_float(new != 0)) });
    import!("change_text", |caller, new: i32, ptr: i32, cap: i32| -> i32 {
        let host = unsafe { host(&caller) };
        let text = host.change_text(new != 0);
        write_text(&mut caller, ptr, cap, text)
    });
    import!("find_attribute", |caller, ptr: i32, len: i32| -> i32 {
        let name = read_text(&mut caller, ptr, len)?;
        Ok(unsafe { host(&caller) }.find_attribute(&name).map_or(-1, |id| id as i32))
    });
    import!("mu_value", |caller, mu: i32, attribute: i32| -> f64 { Ok(unsafe { host(&caller) }.mu_value(mu as u32, attribute as u32)) });
    import!("set_mu_value", |caller, mu: i32, attribute: i32, value: f64| -> i32 { Ok(unsafe { host(&caller) }.set_mu_value(mu as u32, attribute as u32, value) as i32) });
    import!("object_value", |caller, o: i32, attribute: i32| -> f64 { Ok(unsafe { host(&caller) }.object_value(o as u32, attribute as u32)) });
    import!("set_object_value", |caller, o: i32, attribute: i32, value: f64| -> i32 { Ok(unsafe { host(&caller) }.set_object_value(o as u32, attribute as u32, value) as i32) });
    import!("text", |caller, value: i32, ptr: i32, cap: i32| -> i32 {
        let host = unsafe { host(&caller) };
        match host.text(value as u32) {
            Some(text) => write_text(&mut caller, ptr, cap, text),
            None => Ok(-1),
        }
    });
    import!("text_value", |caller, ptr: i32, len: i32| -> i32 {
        let text = read_text(&mut caller, ptr, len)?;
        Ok(unsafe { host(&caller) }.text_value(&text).map_or(-1, |value| value as i32))
    });
    import!("give_int", |caller, value: i64| -> () {
        unsafe { host(&caller) }.give_int(value);
        Ok(())
    });
    import!("give_float", |caller, value: f64| -> () {
        unsafe { host(&caller) }.give_float(value);
        Ok(())
    });
    import!("table_of", |caller, o: i32| -> i32 { Ok(or_none(unsafe { host(&caller) }.table_of(o as u32))) });
    import!("table_rows", |caller, t: i32| -> i32 { Ok(or_none(unsafe { host(&caller) }.table_size(t as u32).map(|(rows, _)| rows))) });
    import!("table_columns", |caller, t: i32| -> i32 { Ok(or_none(unsafe { host(&caller) }.table_size(t as u32).map(|(_, columns)| columns))) });
    import!("column_named", |caller, t: i32, ptr: i32, len: i32| -> i32 {
        let name = read_text(&mut caller, ptr, len)?;
        Ok(or_none(unsafe { host(&caller) }.column_named(t as u32, &name)))
    });
    import!("column_of_object", |caller, t: i32, o: i32| -> i32 { Ok(or_none(unsafe { host(&caller) }.column_of_object(t as u32, o as u32))) });
    import!("column_of_class", |caller, t: i32, class: i32| -> i32 { Ok(or_none(unsafe { host(&caller) }.column_of_class(t as u32, class as u32))) });
    import!("column_of_mu", |caller, t: i32, mu: i32| -> i32 { Ok(or_none(unsafe { host(&caller) }.column_of_mu(t as u32, mu as u32))) });
    import!("row_of", |caller, t: i32, what: i32, entry: f64| -> i32 { Ok(or_none(unsafe { host(&caller) }.row_of(t as u32, what, entry))) });
    import!("row_named", |caller, t: i32, ptr: i32, len: i32| -> i32 {
        let name = read_text(&mut caller, ptr, len)?;
        Ok(or_none(unsafe { host(&caller) }.row_named(t as u32, &name)))
    });
    import!("row_of_mu", |caller, t: i32, mu: i32| -> i32 { Ok(or_none(unsafe { host(&caller) }.row_of_mu(t as u32, mu as u32))) });
    import!("cell", |caller, t: i32, column: i32, row: i32| -> f64 { Ok(unsafe { host(&caller) }.cell(t as u32, column as u32, row as u32)) });
    import!("read_column", |caller, t: i32, column: i32, ptr: i32, cap: i32| -> i32 {
        let host = unsafe { host(&caller) };
        write_numbers(&mut caller, ptr, cap, host.column(t as u32, column as u32).iter().copied())
    });
    import!("read_row", |caller, t: i32, row: i32, ptr: i32, cap: i32| -> i32 {
        let host = unsafe { host(&caller) };
        write_numbers(&mut caller, ptr, cap, host.row(t as u32, row as u32))
    });
    import!("set_cell", |caller, t: i32, column: i32, row: i32, value: f64| -> i32 { Ok(unsafe { host(&caller) }.set_cell(t as u32, column as u32, row as u32, value) as i32) });
    import!("append_row", |caller, t: i32, ptr: i32, count: i32| -> i32 {
        let values = read_numbers(&mut caller, ptr, count)?;
        Ok(unsafe { host(&caller) }.append_row(t as u32, &values) as i32)
    });
    import!("delete_row", |caller, t: i32, row: i32| -> i32 { Ok(unsafe { host(&caller) }.delete_row(t as u32, row as u32) as i32) });
    import!("restore_table", |caller, t: i32| -> i32 { Ok(unsafe { host(&caller) }.restore_table(t as u32) as i32) });
    macro_rules! searching {
        ($name:literal, |$host:ident, $terms:ident, $table:ident $(, $arg:ident)*| $found:expr) => {
            import!($name, |caller, $table: i32 $(, $arg: i32)*, ptr: i32, count: i32| -> i32 {
                let memory = memory(&mut caller)?;
                let $host = unsafe { host(&caller) };
                let $terms = read_terms(memory.data(&caller), ptr, count, CodeTerm::condition)?;
                let found = $found;
                drop($terms);
                charge(&mut caller, $host)?;
                Ok(found)
            });
        };
    }
    searching!("find_row", |host, terms, t, from| host.find_row(t as u32, from as u32, &terms));
    searching!("count_rows", |host, terms, t| host.count_rows(t as u32, &terms));
    searching!("find_rows", |host, terms, t| host.find_rows(t as u32, &terms));
    import!("found_rows", |caller, ptr: i32, cap: i32| -> i32 {
        let memory = memory(&mut caller)?;
        let found = unsafe { host(&caller) }.found_rows();
        let (start, n) = (ptr as u32 as usize, found.len().min(cap as u32 as usize));
        let target = memory.data_mut(&mut caller).get_mut(start..start + n * 4).ok_or_else(|| wasmtime::Error::msg("room outside the module's memory"))?;
        target.as_chunks_mut().0.iter_mut().zip(found).for_each(|(bytes, row)| *bytes = row.to_le_bytes());
        Ok(found.len() as i32)
    });
    import!("column_figure", |caller, t: i32, column: i32, which: i32| -> f64 {
        let host = unsafe { host(&caller) };
        let figure = host.column_figure(t as u32, column as u32, which);
        charge(&mut caller, host)?;
        Ok(figure)
    });
    import!("insert_rows", |caller, t: i32, before: i32, width: i32, ptr: i32, count: i32| -> i32 {
        let values = read_numbers(&mut caller, ptr, count)?;
        let host = unsafe { host(&caller) };
        let done = host.insert_rows(t as u32, before, width as u32, &values);
        charge(&mut caller, host)?;
        Ok(done as i32)
    });
    import!("copy_rows", |caller, t: i32, from: i32| -> i32 {
        let host = unsafe { host(&caller) };
        let done = host.copy_rows(t as u32, from as u32);
        charge(&mut caller, host)?;
        Ok(done as i32)
    });
    import!("delete_rows", |caller, t: i32, ptr: i32, count: i32| -> i32 {
        let rows = read_ints(&mut caller, ptr, count)?;
        let host = unsafe { host(&caller) };
        let done = host.delete_rows(t as u32, rows);
        charge(&mut caller, host)?;
        Ok(done as i32)
    });
    import!("delete_range", |caller, t: i32, from: i32, to: i32| -> i32 {
        let host = unsafe { host(&caller) };
        let done = host.delete_range(t as u32, from as u32, to);
        charge(&mut caller, host)?;
        Ok(done as i32)
    });
    import!("clear_table", |caller, t: i32| -> i32 { Ok(unsafe { host(&caller) }.clear_table(t as u32) as i32) });
    import!("sort_table", |caller, t: i32, ptr: i32, count: i32| -> i32 {
        let memory = memory(&mut caller)?;
        let host = unsafe { host(&caller) };
        let done = host.sort_table(t as u32, &read_terms(memory.data(&caller), ptr, count, CodeTerm::sort)?);
        charge(&mut caller, host)?;
        Ok(done as i32)
    });
    import!("take_row", |caller, t: i32, last: i32, ptr: i32, cap: i32| -> i32 {
        let host = unsafe { host(&caller) };
        match host.take_row(t as u32, last != 0) {
            Some(cells) => write_numbers(&mut caller, ptr, cap, cells.into_iter()),
            None if host.refusal_kind() == refusal_kind::NONE => Ok(NONE_FOUND),
            None => Ok(REFUSED),
        }
    });
    // A length below 0 is no name: the file the table remembers.
    macro_rules! csv {
        ($name:literal, $function:ident) => {
            import!($name, |caller, t: i32, ptr: i32, len: i32| -> i32 {
                let file = if len < 0 { None } else { Some(read_text(&mut caller, ptr, len)?) };
                let host = unsafe { host(&caller) };
                let done = host.$function(t as u32, file.as_deref());
                charge(&mut caller, host)?;
                Ok(done as i32)
            });
        };
    }
    csv!("read_csv", read_csv);
    csv!("write_csv", write_csv);
    import!("current_order", |caller, o: i32| -> i32 { Ok(or_none(unsafe { host(&caller) }.current_order(o as u32))) });
    import!("refusal_kind", |caller| -> i32 { Ok(unsafe { host(&caller) }.refusal_kind()) });
    import!("find_class", |caller, ptr: i32, len: i32| -> i32 {
        let name = read_text(&mut caller, ptr, len)?;
        Ok(or_none(unsafe { host(&caller) }.find_class(&name)))
    });
    import!("class_name", |caller, class: i32, ptr: i32, cap: i32| -> i32 {
        let host = unsafe { host(&caller) };
        match host.class_name(class as u32) {
            Some(name) => write_text(&mut caller, ptr, cap, name),
            None => Ok(-1),
        }
    });
    import!("class_of_mu", |caller, mu: i32| -> i32 { Ok(or_none(unsafe { host(&caller) }.class_of_mu(mu as u32))) });
    import!("class_of_object", |caller, o: i32| -> i32 { Ok(or_none(unsafe { host(&caller) }.class_of_object(o as u32))) });
    import!("load_count", |caller, mu: i32| -> i32 { Ok(unsafe { host(&caller) }.load_count(mu as u32) as i32) });
    import!("load_mu", |caller, mu: i32, at: i32| -> i64 { Ok(unsafe { host(&caller) }.load_mu(mu as u32, at as u32).map_or(-1, i64::from)) });
    import!("load_onto", |caller, mu: i32, carrier: i32, place: i32| -> i32 { Ok(unsafe { host(&caller) }.load_onto(mu as u32, carrier as u32, place) as i32) });
    import!("unload_to", |caller, mu: i32, to: i32| -> i32 { Ok(unsafe { host(&caller) }.unload_to(mu as u32, to as u32) as i32) });
    import!("random", |caller, o: i32| -> f64 { Ok(unsafe { host(&caller) }.random(o as u32)) });
    import!("move_mu", |caller, mu: i32, to: i32| -> i32 { Ok(unsafe { host(&caller) }.move_mu(mu as u32, to as u32) as i32) });
    import!("place_mu", |caller, mu: i32, to: i32, at: f64, point: i32| -> i32 { Ok(unsafe { host(&caller) }.place_mu(mu as u32, to as u32, at, point) as i32) });
    import!("set_process_time", |caller, o: i32, millis: i64| -> i32 { Ok(unsafe { host(&caller) }.set_process_time(o as u32, millis) as i32) });
    import!("set_work_time", |caller, o: i32, mu: i32, millis: i64| -> i32 { Ok(unsafe { host(&caller) }.set_work_time(o as u32, mu as u32, millis) as i32) });
    import!("pause", |caller, o: i32, on: i32| -> i32 { Ok(unsafe { host(&caller) }.pause(o as u32, on != 0) as i32) });
    import!("stop", |caller, o: i32, on: i32| -> i32 { Ok(unsafe { host(&caller) }.stop(o as u32, on != 0) as i32) });
    import!("call_at", |caller, after: i64, data: i32| -> i32 { Ok(unsafe { host(&caller) }.call_at(after, data as u32) as i32) });
    import!("refusal", |caller, ptr: i32, cap: i32| -> i32 {
        let host = unsafe { host(&caller) };
        write_text(&mut caller, ptr, cap, host.refusal())
    });
    import!("log", |caller, ptr: i32, len: i32| -> () {
        let message = read_text(&mut caller, ptr, len)?;
        unsafe { host(&caller) }.log(&message);
        Ok(())
    });
    import!("fail", |caller, ptr: i32, len: i32| -> () {
        let message = read_text(&mut caller, ptr, len)?;
        caller.data_mut().failed = Some(message);
        Ok(())
    });
    Ok(())
}
