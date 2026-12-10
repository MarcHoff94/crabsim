//! Stopping user code at a line of its sources (spec issue 156, PR 3c-2): breakpoints at a file's
//! line, stepping to the next line, and at each stop the call stack and the variables, for a
//! debugger such as the catalogue's `debug_*` operations.
//!
//! A module built with debug information (DWARF) and loaded into a library made with
//! `Library::for_debugging` runs under wasmtime's guest debugging, which stops at an instruction
//! with the module's frames still on the stack. The run's own `Code` is given a `Debugging` with
//! `Code::debug_with`; its copies, such as those a debugger makes to show what a call does, never
//! stop. At a stop the `Debugger` is called on the run's thread, inside the call, and the run
//! waits until it answers how to go on.

use crate::host::Host;
use crate::lines::LineInfo;
use crate::{Library, LogLine, ModuleKind};
use crabsim::hooks::HookCall;
use crabsim::HookRun;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};

pub use crate::lines::{CodeLine, Frame};

/// How a stopped call goes on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Resume {
    /// To the next breakpoint.
    Continue,
    /// To the next line of the module's own sources: in this function or the one it returns to,
    /// or with `into`, also in a function it calls. A call that ends first stops the run before
    /// the next call of code.
    Step { into: bool },
    /// Ends the call, failing it as stopped by the debugger.
    Abort,
}

/// Where a call stopped.
#[derive(Debug, Clone)]
pub struct LineStop {
    /// The module, as the model names it.
    pub module: String,
    /// The file, from the module's crate folder: `src/lib.rs`.
    pub file: String,
    pub line: u32,
    pub column: u32,
    /// The call stack, innermost first, the functions inlined into a frame before it.
    pub frames: Vec<Frame>,
    /// The innermost frame's variables, each as `name: type = value`, or `name: type (not shown)`.
    pub variables: Vec<String>,
    /// The lines the code logged since the last stop, while the run keeps them
    /// (`Options::keep_log`).
    pub log: Vec<LogLine>,
}

/// Told when the code stops at a line, on the run's thread, with the call and the run as the
/// code sees it, which the debugger may read and change only as code could: hook breakpoints,
/// stopping before the next call. It answers how to go on, waiting as long as it likes.
pub trait Debugger: Send + Sync {
    fn stopped(&self, stop: LineStop, debugging: &Debugging, call: &HookCall, run: &mut HookRun<'_>) -> Resume;
}

/// Where a run's code stops at lines, shared by its `Code` and the debugger.
pub struct Debugging {
    debugger: Box<dyn Debugger>,
    /// Each module's debug information, by its name.
    lines: HashMap<String, Arc<LineInfo>>,
    state: Mutex<State>,
}

#[derive(Default)]
pub(crate) struct State {
    /// Changes whenever the breakpoints do, so each module's instance sets its own again.
    pub(crate) generation: u64,
    /// The places in each module where a breakpoint's line begins.
    pub(crate) by_module: HashMap<String, Vec<u32>>,
    pub(crate) step: Option<Step>,
}

#[derive(Debug, Clone)]
pub(crate) struct Step {
    pub(crate) into: bool,
    /// Where it steps from; none when it steps into a call not begun.
    pub(crate) from: Option<Spot>,
}

#[derive(Debug, Clone)]
pub(crate) struct Spot {
    pub(crate) depth: usize,
    pub(crate) file: String,
    pub(crate) line: u32,
}

impl Debugging {
    /// Debugging for the code of `library`, which should be one made by `Library::for_debugging`:
    /// its modules with debug information can stop at lines.
    pub fn new(library: &Library, debugger: Box<dyn Debugger>) -> Arc<Debugging> {
        let lines = library
            .modules
            .iter()
            .filter_map(|module| match &module.kind {
                ModuleKind::Wasm(compiled, _) => compiled.lines.clone().map(|lines| (module.name.clone(), lines)),
                ModuleKind::Native(_) => None,
            })
            .collect();
        Arc::new(Debugging { debugger, lines, state: Mutex::new(State::default()) })
    }

    /// The modules that can stop at lines, sorted.
    pub fn modules(&self) -> Vec<String> {
        let mut modules: Vec<String> = self.lines.keys().cloned().collect();
        modules.sort();
        modules
    }

    /// The source files of a module that have code, from its crate folder.
    pub fn files(&self, module: &str) -> Vec<String> {
        self.lines.get(module).map(|lines| lines.own_files()).unwrap_or_default()
    }

    /// Where a breakpoint at `line` of `file` in `module` stops: that line, or the next below it
    /// with code.
    pub fn code_line(&self, module: &str, file: &str, line: u32) -> Result<CodeLine, String> {
        match self.lines.get(module) {
            Some(lines) => lines.code_line(file, line).map_err(|message| format!("code module `{module}` {message}")),
            None => Err(format!("code module `{module}` has no debug information, so it can't stop at a line")),
        }
    }

    /// Sets the line breakpoints, each a module and a line `code_line` gave, replacing those set.
    pub fn set_lines(&self, lines: &[(String, CodeLine)]) {
        let mut state = self.state();
        state.generation += 1;
        state.by_module.clear();
        for (module, line) in lines {
            state.by_module.entry(module.clone()).or_default().extend(&line.pcs);
        }
    }

    /// Steps into the next call made: its first line of the module's own sources, or, for a
    /// module that can't stop at lines, the run stops before the call after it.
    pub fn step_into_next_call(&self) {
        self.state().step = Some(Step { into: true, from: None });
    }

    pub(crate) fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Ends a step the call didn't stop in, saying whether there was one.
    pub(crate) fn end_step(&self) -> bool {
        self.state().step.take().is_some()
    }

    /// The code reached a place it may stop at: an instruction at a breakpoint, or any while
    /// stepping. `chain` holds the place of each frame, innermost first. Decides whether it is a
    /// stop, and if so asks the debugger and gives its answer.
    pub(crate) fn reached(&self, module: &str, lines: &LineInfo, chain: &[u32], read: &mut dyn FnMut(u64, &str, u32) -> Vec<String>, host: Option<&mut Host<'_, '_>>) -> Option<Resume> {
        let pc = *chain.first()?;
        let addr = lines.address(pc)?;
        let (file, line, column) = lines.own_line(addr)?;
        let depth = chain.len();
        {
            let state = self.state();
            let at_breakpoint = state.by_module.get(module).is_some_and(|pcs| pcs.contains(&pc));
            let stepped = state.step.as_ref().is_some_and(|step| match &step.from {
                None => true,
                Some(from) => {
                    let moved = file != from.file || line != from.line;
                    if step.into { depth != from.depth || moved } else { depth < from.depth || (depth == from.depth && moved) }
                }
            });
            if !(at_breakpoint || stepped) {
                return None;
            }
        }
        let host = host?;
        let frames = chain.iter().filter_map(|&pc| lines.address(pc)).flat_map(|addr| lines.frames(addr)).collect();
        let variables = read(addr, &file, line);
        let log = host.take_log_lines();
        let stop = LineStop { module: module.to_string(), file: file.clone(), line, column, frames, variables, log };
        let (call, run) = host.call_and_run();
        let resume = self.debugger.stopped(stop, self, call, run);
        let mut state = self.state();
        state.step = match resume {
            Resume::Step { into } => Some(Step { into, from: Some(Spot { depth, file, line }) }),
            Resume::Continue | Resume::Abort => None,
        };
        Some(resume)
    }
}
