//! A module's debug information, for stopping at a line of its sources (spec issue 156, PR 3c-2):
//! its DWARF, which a module built with debug information carries in custom sections, read for
//! where each line's code is, which line and function an instruction belongs to, and the values
//! of a function's variables while it is stopped.
//!
//! DWARF in WebAssembly gives addresses as offsets into the code section, so an instruction's
//! place in the module, which wasmtime's breakpoints and frames use, is the code section's start
//! plus its DWARF address. A Rust build without optimisation keeps its variables in linear
//! memory, at an offset from a frame base held in one of the function's wasm locals; a value held
//! in a wasm local itself is read from the frame too.

use crabsim::time::format_time_exact;
use crabsim::SimTime;
use gimli::{AttributeValue, EndianArcSlice, LittleEndian, Operation, Reader, UnitRef};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use wasmtime::Val;

type R = EndianArcSlice<LittleEndian>;

/// The longest text a variable shows.
const TEXT_SHOWN: usize = 200;

/// A run of instructions belonging to one line.
#[derive(Debug, Clone, Copy)]
struct Row {
    /// DWARF address: offset into the code section.
    addr: u64,
    end: u64,
    file: u32,
    line: u32,
    column: u32,
}

/// What a module's debug information says.
pub(crate) struct LineInfo {
    /// Where the code section starts in the module.
    code_start: u64,
    /// The module's own crate folder, as the build named it, with `/` between its parts: the
    /// folder of the compilation unit holding its hook functions.
    root: Option<String>,
    files: Vec<String>,
    /// By address.
    rows: Vec<Row>,
    context: Mutex<addr2line::Context<R>>,
}

/// A line of the module's own sources with code, and where that code starts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodeLine {
    /// The file, from the module's own crate folder: `src/lib.rs`.
    pub file: String,
    pub line: u32,
    /// The places in the module where a run of the line's code begins.
    pub(crate) pcs: Vec<u32>,
}

/// Where an instruction is: its function and line, with the functions inlined into it first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub function: String,
    /// The file, from the module's own crate folder for its own sources, as the build named it
    /// otherwise.
    pub file: Option<String>,
    pub line: Option<u32>,
    /// Whether it is in the module's own sources rather than crabsim-guest's or Rust's.
    pub own: bool,
}

impl LineInfo {
    /// Reads a module's debug information, if it has any. `hook_export` is one of the functions it
    /// exports for crabsim, whose crate is the module's own.
    pub(crate) fn read(bytes: &[u8], hook_export: &str) -> Option<LineInfo> {
        let mut code_start = None;
        let mut sections: HashMap<String, Arc<[u8]>> = HashMap::new();
        let mut imported_functions = 0u32;
        let mut exported = None;
        let mut bodies: Vec<std::ops::Range<u64>> = Vec::new();
        for payload in wasmparser::Parser::new(0).parse_all(bytes) {
            match payload.ok()? {
                wasmparser::Payload::ImportSection(imports) => {
                    for import in imports.into_imports() {
                        if matches!(import.ok()?.ty, wasmparser::TypeRef::Func(_) | wasmparser::TypeRef::FuncExact(_)) {
                            imported_functions += 1;
                        }
                    }
                }
                wasmparser::Payload::ExportSection(exports) => {
                    for export in exports {
                        let export = export.ok()?;
                        if export.name == hook_export && export.kind == wasmparser::ExternalKind::Func {
                            exported = Some(export.index);
                        }
                    }
                }
                wasmparser::Payload::CodeSectionStart { unchecked_range, .. } => code_start = Some(unchecked_range.start),
                wasmparser::Payload::CodeSectionEntry(body) => bodies.push(body.range()),
                wasmparser::Payload::CustomSection(section) if section.name().starts_with(".debug_") => {
                    sections.insert(section.name().to_string(), Arc::from(section.data()));
                }
                _ => {}
            }
        }
        if !sections.contains_key(".debug_info") || !sections.contains_key(".debug_line") {
            return None;
        }
        let code_start = code_start?;
        let empty: Arc<[u8]> = Arc::from(&[][..]);
        let dwarf = gimli::Dwarf::load(|id: gimli::SectionId| -> Result<R, gimli::Error> {
            Ok(EndianArcSlice::new(sections.get(id.name()).cloned().unwrap_or_else(|| empty.clone()), LittleEndian))
        })
        .ok()?;
        let mut files: Vec<String> = Vec::new();
        let mut file_index: HashMap<String, u32> = HashMap::new();
        let mut rows = Vec::new();
        // Every unit's line table, read whole: each row runs to the next in its sequence.
        let mut headers = dwarf.units();
        while let Ok(Some(header)) = headers.next() {
            let Ok(unit) = dwarf.unit(header) else { continue };
            let unit_ref = UnitRef::new(&dwarf, &unit);
            let Some(program) = unit.line_program.clone() else { continue };
            let mut table = program.rows();
            let mut sequence: Vec<Row> = Vec::new();
            let mut paths: HashMap<u64, Option<u32>> = HashMap::new();
            while let Ok(Some((_, row))) = table.next_row() {
                let addr = row.address();
                if let Some(last) = sequence.last_mut() {
                    last.end = addr;
                }
                if row.end_sequence() {
                    // A sequence of code the linker dropped starts at 0, or at its tombstone.
                    if sequence.first().is_some_and(|first| first.addr != 0 && first.addr < 0xffff_fff0) {
                        rows.extend(sequence.drain(..).filter(|row| row.end > row.addr));
                    }
                    sequence.clear();
                    continue;
                }
                let index = *paths.entry(row.file_index()).or_insert_with(|| {
                    let file = file_path(unit_ref, row.file_index())?;
                    Some(*file_index.entry(file.clone()).or_insert_with(|| {
                        files.push(file);
                        files.len() as u32 - 1
                    }))
                });
                let (Some(index), Some(line)) = (index, row.line()) else {
                    sequence.push(Row { addr, end: addr, file: u32::MAX, line: 0, column: 0 });
                    continue;
                };
                let column = match row.column() {
                    gimli::ColumnType::LeftEdge => 0,
                    gimli::ColumnType::Column(column) => column.get() as u32,
                };
                sequence.push(Row { addr, end: addr, file: index, line: line.get() as u32, column });
            }
        }
        rows.retain(|row| row.file != u32::MAX);
        let context = addr2line::Context::from_dwarf(dwarf).ok()?;
        rows.sort_by_key(|row| row.addr);
        // The crate holding a hook function is the module's own.
        let probe = exported.and_then(|index| index.checked_sub(imported_functions)).and_then(|defined| bodies.get(defined as usize)).map(|body| (body.start + (body.end - body.start) / 2) - code_start);
        let root = probe.and_then(|probe| {
            let unit = context.find_dwarf_and_unit(probe).skip_all_loads()?;
            let dir = unit.comp_dir.as_ref()?.to_string_lossy().ok()?.replace('\\', "/");
            Some(dir.trim_end_matches('/').to_string())
        });
        Some(LineInfo { code_start, root, files, rows, context: Mutex::new(context) })
    }

    fn own(&self, file: &str) -> bool {
        match &self.root {
            Some(root) => file.strip_prefix(root.as_str()).is_some_and(|rest| rest.starts_with('/')),
            None => !(file.contains("/rustc/") || file.contains("/.cargo/") || file.contains("/rust/deps/")),
        }
    }

    /// A file as shown: from the crate folder for the module's own.
    fn shown(&self, file: &str) -> String {
        match &self.root {
            Some(root) if self.own(file) => file[root.len() + 1..].to_string(),
            _ => file.to_string(),
        }
    }

    /// The module's own source files that have code, as shown.
    pub fn own_files(&self) -> Vec<String> {
        let mut own: Vec<String> = self.files.iter().filter(|file| self.own(file)).map(|file| self.shown(file)).collect();
        own.sort();
        own
    }

    /// The line `line` of `file` (`src/lib.rs`, or its end, such as `lib.rs`) as a breakpoint
    /// stops at it: that line, or the next one below it that has code.
    pub fn code_line(&self, file: &str, line: u32) -> Result<CodeLine, String> {
        let file = file.replace('\\', "/");
        let file = file.trim_start_matches("./");
        let matching: Vec<u32> = (0..self.files.len() as u32)
            .filter(|&index| {
                let full = &self.files[index as usize];
                self.own(full) && {
                    let shown = self.shown(full);
                    shown == file || shown.ends_with(&format!("/{file}"))
                }
            })
            .collect();
        let index = match matching.as_slice() {
            [index] => *index,
            [] => return Err(format!("has no source file `{file}` with code; its files are {}", self.own_files().join(", "))),
            _ => {
                let names: Vec<String> = matching.iter().map(|&index| self.shown(&self.files[index as usize])).collect();
                return Err(format!("has several files `{file}`: {}", names.join(", ")));
            }
        };
        let found = self.rows.iter().filter(|row| row.file == index && row.line >= line).map(|row| row.line).min();
        let Some(found) = found else {
            return Err(format!("has no code at line {line} of {} or below it", self.shown(&self.files[index as usize])));
        };
        // A statement's code is often split into several runs, by code of other lines between
        // them, each of which a breakpoint would stop at. The first run in each function is
        // where the statement begins.
        let mut first: Vec<(String, u64)> = Vec::new();
        for row in self.rows.iter().filter(|row| row.file == index && row.line == found) {
            let function = self.frames(row.addr).last().map(|frame| frame.function.clone()).unwrap_or_default();
            match first.iter_mut().find(|(name, _)| *name == function) {
                Some((_, addr)) => *addr = (*addr).min(row.addr),
                None => first.push((function, row.addr)),
            }
        }
        let mut pcs: Vec<u32> = first.into_iter().map(|(_, addr)| (self.code_start + addr) as u32).collect();
        pcs.sort_unstable();
        Ok(CodeLine { file: self.shown(&self.files[index as usize]), line: found, pcs })
    }

    /// The DWARF address of a place in the module.
    pub(crate) fn address(&self, pc: u32) -> Option<u64> {
        (pc as u64).checked_sub(self.code_start)
    }

    /// The line an instruction belongs to, as shown, with its column, if it is in the module's
    /// own sources.
    pub(crate) fn own_line(&self, addr: u64) -> Option<(String, u32, u32)> {
        let at = self.rows.partition_point(|row| row.addr <= addr).checked_sub(1)?;
        let row = &self.rows[at];
        if addr >= row.end {
            return None;
        }
        let file = &self.files[row.file as usize];
        self.own(file).then(|| (self.shown(file), row.line, row.column))
    }

    /// The function an instruction is in and where, with the functions inlined into it first.
    pub(crate) fn frames(&self, addr: u64) -> Vec<Frame> {
        let context = self.context.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut found = Vec::new();
        let Ok(mut frames) = context.find_frames(addr).skip_all_loads() else { return found };
        while let Ok(Some(frame)) = frames.next() {
            let function = frame.function.as_ref().and_then(|name| name.demangle().ok()).map(|name| tidy(name.as_ref())).unwrap_or_else(|| "?".to_string());
            let file: Option<String> = frame.location.as_ref().and_then(|location| location.file).map(|file| file.replace('\\', "/"));
            let line = frame.location.as_ref().and_then(|location| location.line);
            let own = file.as_deref().is_some_and(|file| self.own(file));
            found.push(Frame { function, file: file.map(|file| self.shown(&file)), line, own });
        }
        found
    }

    /// The variables in scope at an instruction, each as `name: type = value`, or with
    /// `(not shown)` for a type crabsim doesn't show: whole and real numbers, true or false,
    /// text, and crabsim-guest's `Object`, `Mu` and `Time`. `locals` are the frame's wasm locals
    /// and `memory` the module's memory; `object` names an object by its id.
    pub(crate) fn variables(&self, addr: u64, line: Option<(&str, u32)>, locals: &[Val], memory: &[u8], object: &dyn Fn(u32) -> Option<String>) -> Vec<String> {
        let context = self.context.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(unit) = context.find_dwarf_and_unit(addr).skip_all_loads() else { return Vec::new() };
        let mut found = None;
        if let Ok(mut tree) = unit.entries_tree(None)
            && let Ok(root) = tree.root()
        {
            let _ = find_function(unit, root, addr, &mut found);
        }
        let Some(found) = found else { return Vec::new() };
        let reading = Reading { unit, locals, memory, object };
        let frame_base = found.frame_base.as_ref().and_then(|value| reading.place(value, addr, None)).map(|place| match place {
            Place::Local(value) => bits(&value),
            Place::Memory(address) => address,
        });
        let current = line.map(|(file, line)| (self.root.as_ref().map_or(file.to_string(), |root| format!("{root}/{file}")), line));
        let mut shown = Vec::new();
        for variable in &found.variables {
            let Some(name) = variable.attr_value(gimli::DW_AT_name).and_then(|name| unit.attr_string(name).ok()).and_then(|name| name.to_string_lossy().ok().map(|name| name.into_owned())) else {
                continue;
            };
            if matches!(variable.attr_value(gimli::DW_AT_artificial), Some(AttributeValue::Flag(true))) {
                continue;
            }
            // A variable declared further down the same file isn't set yet.
            if let Some((file, line)) = &current
                && let (Some(AttributeValue::Udata(decl_line)), Some(AttributeValue::FileIndex(decl_file))) = (variable.attr_value(gimli::DW_AT_decl_line), variable.attr_value(gimli::DW_AT_decl_file))
                && decl_line > *line as u64
                && file_path(unit, decl_file).is_some_and(|path| &path == file)
            {
                continue;
            }
            let place = variable.attr_value(gimli::DW_AT_location).and_then(|value| reading.place(&value, addr, frame_base));
            let ty = match variable.attr_value(gimli::DW_AT_type) {
                Some(AttributeValue::UnitRef(offset)) => Some(offset),
                _ => None,
            };
            let type_name = ty.map(|ty| reading.type_name(ty)).unwrap_or_else(|| "?".to_string());
            let value = match (ty, place) {
                (Some(ty), Some(place)) => reading.value(ty, place),
                _ => None,
            };
            if shown.iter().any(|line: &String| line.starts_with(&format!("{name}: "))) {
                // An inner scope's variable of the same name hides the outer one, which came first.
                shown.retain(|line: &String| !line.starts_with(&format!("{name}: ")));
            }
            shown.push(match value {
                Some(value) => format!("{name}: {type_name} = {value}"),
                None => format!("{name}: {type_name} (not shown)"),
            });
        }
        shown
    }
}

/// A function's name without the hashes and crate numbers a build gives it.
fn tidy(name: &str) -> String {
    let mut tidy = String::new();
    let mut depth = 0;
    for c in name.chars() {
        match c {
            '[' => depth += 1,
            ']' if depth > 0 => depth -= 1,
            _ if depth == 0 => tidy.push(c),
            _ => {}
        }
    }
    match tidy.rsplit_once("::h") {
        Some((head, hash)) if hash.len() == 16 && hash.chars().all(|c| c.is_ascii_hexdigit()) => head.to_string(),
        _ => tidy,
    }
}

/// The function holding an instruction, with its frame base and the variables in the scopes
/// around the instruction, outer first.
struct Found {
    frame_base: Option<AttributeValue<R>>,
    variables: Vec<gimli::DebuggingInformationEntry<R>>,
}

fn contains(unit: UnitRef<'_, R>, entry: &gimli::DebuggingInformationEntry<R>, addr: u64) -> bool {
    let Ok(mut ranges) = unit.die_ranges(entry) else { return false };
    while let Ok(Some(range)) = ranges.next() {
        if range.begin <= addr && addr < range.end {
            return true;
        }
    }
    false
}

fn find_function(unit: UnitRef<'_, R>, node: gimli::EntriesTreeNode<'_, '_, R>, addr: u64, found: &mut Option<Found>) -> Result<(), gimli::Error> {
    let mut children = node.children();
    while let Some(child) = children.next()? {
        let entry = child.entry().clone();
        if entry.tag() == gimli::DW_TAG_subprogram {
            if contains(unit, &entry, addr) {
                let mut variables = Vec::new();
                collect(unit, child, addr, &mut variables)?;
                *found = Some(Found { frame_base: entry.attr_value(gimli::DW_AT_frame_base), variables });
                return Ok(());
            }
            continue;
        }
        find_function(unit, child, addr, found)?;
        if found.is_some() {
            return Ok(());
        }
    }
    Ok(())
}

fn collect(unit: UnitRef<'_, R>, node: gimli::EntriesTreeNode<'_, '_, R>, addr: u64, variables: &mut Vec<gimli::DebuggingInformationEntry<R>>) -> Result<(), gimli::Error> {
    let mut children = node.children();
    while let Some(child) = children.next()? {
        let entry = child.entry().clone();
        match entry.tag() {
            gimli::DW_TAG_variable | gimli::DW_TAG_formal_parameter => variables.push(entry),
            gimli::DW_TAG_lexical_block if contains(unit, &entry, addr) => collect(unit, child, addr, variables)?,
            gimli::DW_TAG_inlined_subroutine if contains(unit, &entry, addr) => {
                // The inlined function's own variables are those of the instruction's frame.
                variables.clear();
                collect(unit, child, addr, variables)?;
            }
            _ => {}
        }
    }
    Ok(())
}

/// A file of a unit's line table by its index, as a full path with `/` between its parts.
fn file_path(unit: UnitRef<'_, R>, index: u64) -> Option<String> {
    let program = unit.line_program.as_ref()?;
    let header = program.header();
    let file = header.file(index)?;
    let text = |value: AttributeValue<R>| -> Option<String> { unit.attr_string(value).ok().and_then(|text| text.to_string_lossy().ok().map(|text| text.replace('\\', "/"))) };
    let name = text(file.path_name())?;
    if name.starts_with('/') || name.chars().nth(1) == Some(':') {
        return Some(name);
    }
    let mut dir = file.directory(header).and_then(text).unwrap_or_default();
    if !(dir.starts_with('/') || dir.chars().nth(1) == Some(':'))
        && let Some(comp_dir) = unit.comp_dir.as_ref().and_then(|dir| dir.to_string_lossy().ok())
    {
        dir = if dir.is_empty() { comp_dir.replace('\\', "/") } else { format!("{}/{dir}", comp_dir.replace('\\', "/")) };
    }
    Some(if dir.is_empty() { name } else { format!("{}/{name}", dir.trim_end_matches('/')) })
}

/// Where a variable's value is.
#[derive(Debug, Clone, Copy)]
enum Place {
    Memory(u64),
    /// In a wasm local, or worked out: its value.
    Local(Val),
}

fn bits(value: &Val) -> u64 {
    match value {
        Val::I32(v) => *v as u32 as u64,
        Val::I64(v) => *v as u64,
        Val::F32(v) => *v as u64,
        Val::F64(v) => *v,
        _ => 0,
    }
}

/// Reading a stopped frame's variables.
struct Reading<'a> {
    unit: UnitRef<'a, R>,
    locals: &'a [Val],
    memory: &'a [u8],
    object: &'a dyn Fn(u32) -> Option<String>,
}

impl Reading<'_> {
    /// Where a location attribute puts the value at `addr`.
    fn place(&self, value: &AttributeValue<R>, addr: u64, frame_base: Option<u64>) -> Option<Place> {
        let expression = match value {
            AttributeValue::Exprloc(expression) => expression.clone(),
            _ => {
                let mut list = self.unit.attr_locations(value.clone()).ok()??;
                loop {
                    let entry = list.next().ok()??;
                    if entry.range.begin <= addr && addr < entry.range.end {
                        break entry.data;
                    }
                }
            }
        };
        self.evaluate(expression, frame_base)
    }

    /// Works out the few DWARF expressions a WebAssembly build gives a variable.
    fn evaluate(&self, expression: gimli::Expression<R>, frame_base: Option<u64>) -> Option<Place> {
        let mut operations = expression.operations(self.unit.encoding());
        let mut stack: Vec<u64> = Vec::new();
        let mut local = None;
        let mut value = false;
        while let Some(operation) = operations.next().ok()? {
            match operation {
                Operation::WasmLocal { index } => {
                    let found = *self.locals.get(index as usize)?;
                    local = Some(found);
                    stack.push(bits(&found));
                }
                Operation::FrameOffset { offset } => stack.push(frame_base?.wrapping_add(offset as u64)),
                Operation::PlusConstant { value } => {
                    let top = stack.pop()?;
                    stack.push(top.wrapping_add(value));
                    local = None;
                }
                Operation::Plus => {
                    let (b, a) = (stack.pop()?, stack.pop()?);
                    stack.push(a.wrapping_add(b));
                    local = None;
                }
                Operation::UnsignedConstant { value } => stack.push(value),
                Operation::SignedConstant { value } => stack.push(value as u64),
                Operation::Address { address } => stack.push(address),
                Operation::Deref { size, .. } => {
                    let address = stack.pop()?;
                    let size = if size == 0 { 4 } else { size as usize };
                    let bytes = self.memory.get(address as usize..address as usize + size)?;
                    let mut word = [0u8; 8];
                    word[..size.min(8)].copy_from_slice(&bytes[..size.min(8)]);
                    stack.push(u64::from_le_bytes(word));
                    local = None;
                }
                Operation::StackValue => value = true,
                Operation::Piece { .. } => break,
                Operation::Nop => {}
                _ => return None,
            }
        }
        if let Some(local) = local
            && stack.len() == 1
        {
            return Some(Place::Local(local));
        }
        let top = stack.pop()?;
        Some(if value { Place::Local(Val::I64(top as i64)) } else { Place::Memory(top) })
    }

    fn entry(&self, offset: gimli::UnitOffset) -> Option<gimli::DebuggingInformationEntry<R>> {
        self.unit.entry(offset).ok()
    }

    fn name(&self, entry: &gimli::DebuggingInformationEntry<R>) -> Option<String> {
        let name = entry.attr_value(gimli::DW_AT_name)?;
        Some(self.unit.attr_string(name).ok()?.to_string_lossy().ok()?.into_owned())
    }

    fn type_of(&self, entry: &gimli::DebuggingInformationEntry<R>) -> Option<gimli::UnitOffset> {
        match entry.attr_value(gimli::DW_AT_type)? {
            AttributeValue::UnitRef(offset) => Some(offset),
            _ => None,
        }
    }

    /// A type's own entry, past typedefs and qualifiers.
    fn resolved(&self, mut offset: gimli::UnitOffset) -> Option<gimli::DebuggingInformationEntry<R>> {
        for _ in 0..16 {
            let entry = self.entry(offset)?;
            match entry.tag() {
                gimli::DW_TAG_typedef | gimli::DW_TAG_const_type | gimli::DW_TAG_volatile_type => offset = self.type_of(&entry)?,
                _ => return Some(entry),
            }
        }
        None
    }

    fn type_name(&self, offset: gimli::UnitOffset) -> String {
        let Some(entry) = self.entry(offset) else { return "?".to_string() };
        match entry.tag() {
            gimli::DW_TAG_pointer_type | gimli::DW_TAG_reference_type => format!("&{}", self.type_of(&entry).map(|inner| self.type_name(inner)).unwrap_or_else(|| "?".to_string())),
            _ => self.name(&entry).map(|name| short(&name)).unwrap_or_else(|| "?".to_string()),
        }
    }

    fn size(&self, entry: &gimli::DebuggingInformationEntry<R>) -> Option<usize> {
        entry.attr_value(gimli::DW_AT_byte_size)?.udata_value().map(|size| size as usize)
    }

    /// `size` bytes at `offset` into the value at `place`.
    fn bytes(&self, place: Place, offset: u64, size: usize) -> Option<Vec<u8>> {
        match place {
            Place::Memory(address) => {
                let start = address.checked_add(offset)? as usize;
                self.memory.get(start..start.checked_add(size)?).map(<[u8]>::to_vec)
            }
            Place::Local(value) if offset == 0 && size <= 8 => Some(bits(&value).to_le_bytes()[..size].to_vec()),
            Place::Local(_) => None,
        }
    }

    fn member_offset(&self, member: &gimli::DebuggingInformationEntry<R>) -> u64 {
        member.attr_value(gimli::DW_AT_data_member_location).and_then(|value| value.udata_value()).unwrap_or(0)
    }

    /// The members of a structure, each with its name, offset and type.
    fn members(&self, structure: &gimli::DebuggingInformationEntry<R>) -> Vec<(String, u64, gimli::UnitOffset)> {
        let mut members = Vec::new();
        let Ok(mut tree) = self.unit.entries_tree(Some(structure.offset())) else { return members };
        let Ok(root) = tree.root() else { return members };
        let mut children = root.children();
        while let Ok(Some(child)) = children.next() {
            let entry = child.entry();
            if entry.tag() == gimli::DW_TAG_member
                && let Some(ty) = self.type_of(entry)
            {
                members.push((self.name(entry).unwrap_or_default(), self.member_offset(entry), ty));
            }
        }
        members
    }

    /// The offset and type of the first member named `name` anywhere inside a structure.
    fn find_member(&self, structure: &gimli::DebuggingInformationEntry<R>, name: &str, depth: u32) -> Option<(u64, gimli::UnitOffset)> {
        if depth > 8 {
            return None;
        }
        let members = self.members(structure);
        if let Some((_, offset, ty)) = members.iter().find(|(member, ..)| member == name) {
            return Some((*offset, *ty));
        }
        members.iter().find_map(|(_, offset, ty)| {
            let inner = self.resolved(*ty)?;
            if inner.tag() != gimli::DW_TAG_structure_type {
                return None;
            }
            self.find_member(&inner, name, depth + 1).map(|(at, ty)| (offset + at, ty))
        })
    }

    fn word(&self, place: Place, offset: u64, size: usize) -> Option<u64> {
        let bytes = self.bytes(place, offset, size)?;
        let mut word = [0u8; 8];
        word[..size.min(8)].copy_from_slice(&bytes[..size.min(8)]);
        Some(u64::from_le_bytes(word))
    }

    fn text(&self, pointer: u64, length: u64) -> Option<String> {
        let shown = (length as usize).min(TEXT_SHOWN * 4);
        let bytes = self.memory.get(pointer as usize..(pointer as usize).checked_add(shown)?)?;
        let text = String::from_utf8_lossy(bytes);
        let mut text: String = text.chars().take(TEXT_SHOWN).collect();
        if (length as usize) > text.len() {
            text.push('…');
        }
        Some(format!("{text:?}"))
    }

    /// A value of the type at `offset`, as shown, or `None` for a type crabsim doesn't show.
    fn value(&self, offset: gimli::UnitOffset, place: Place) -> Option<String> {
        let entry = self.resolved(offset)?;
        match entry.tag() {
            gimli::DW_TAG_base_type => {
                let size = self.size(&entry)?;
                let raw = self.word(place, 0, size)?;
                let encoding = match entry.attr_value(gimli::DW_AT_encoding)? {
                    AttributeValue::Encoding(encoding) => encoding,
                    _ => return None,
                };
                Some(match encoding {
                    gimli::DW_ATE_boolean => (raw & 0xff != 0).to_string(),
                    gimli::DW_ATE_float if size == 8 => format!("{:?}", f64::from_bits(raw)),
                    gimli::DW_ATE_float if size == 4 => format!("{:?}", f32::from_bits(raw as u32)),
                    gimli::DW_ATE_signed | gimli::DW_ATE_signed_char => {
                        let shift = 64 - 8 * size as u32;
                        (((raw << shift) as i64) >> shift).to_string()
                    }
                    gimli::DW_ATE_unsigned | gimli::DW_ATE_unsigned_char => raw.to_string(),
                    gimli::DW_ATE_UTF => format!("{:?}", char::from_u32(raw as u32)?),
                    _ => return None,
                })
            }
            gimli::DW_TAG_structure_type => {
                let name = short(&self.name(&entry)?);
                match name.as_str() {
                    "Object" | "Mu" | "Time" => {
                        let (_, at, ty) = self.members(&entry).into_iter().next()?;
                        let inner = self.resolved(ty)?;
                        let raw = self.word(place, at, self.size(&inner)?)?;
                        Some(match name.as_str() {
                            "Object" => (self.object)(raw as u32).unwrap_or_else(|| format!("object {raw}")),
                            "Mu" => format!("MU {raw}"),
                            _ => format_time_exact(SimTime::from_millis(raw as i64 as u64)),
                        })
                    }
                    "String" => {
                        let (at, _) = self.find_member(&entry, "pointer", 0)?;
                        let (len_at, _) = self.find_member(&entry, "len", 0)?;
                        self.text(self.word(place, at, 4)?, self.word(place, len_at, 4)?)
                    }
                    "&str" => {
                        let (at, _) = self.find_member(&entry, "data_ptr", 0)?;
                        let (len_at, _) = self.find_member(&entry, "length", 0)?;
                        self.text(self.word(place, at, 4)?, self.word(place, len_at, 4)?)
                    }
                    _ => None,
                }
            }
            _ => None,
        }
    }
}

/// A type's name without its path: `Object` for `crabsim_guest::Object`.
fn short(name: &str) -> String {
    if name.starts_with('&') || name.contains('<') {
        return name.to_string();
    }
    name.rsplit("::").next().unwrap_or(name).to_string()
}
