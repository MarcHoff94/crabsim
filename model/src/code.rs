//! A model's user code (ADR 0029): the code modules its hooks name, loaded from the project's
//! `code/` folder (`TreeFolder`, ADR 0049), checked against what each function declares, and built into the
//! engine's hooks.

use crate::{CodeCall, DistributionStrategy, Model, Problem, TreeFolder, escape};
use crabsim::hooks::{Hook, ObjectHooks, Triggers};
use crabsim::{ModelDescription, TriggerPoint, Type};
use crabsim_code::{BindProblem, Binding, Code, Gives, Library, Options, Signature};
use crate::observe::{self, Observes};
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

/// The folder of a models folder that holds its code modules.
pub const CODE_FOLDER: &str = "code";

/// The folder in `code/` holding each model's own code (spec issue 156, PR 3b): a model file at
/// `plant/line.json` has its modules in `code/models/plant/line/`, each `<module>.wasm` with its
/// sources in `<module>/`, as the shared modules sit in `code/` itself.
pub const MODELS_CODE: &str = "models";

/// A model file's own code folder, relative to the models folder: `code/models/` and its path
/// without `.json`, with `/` between its parts.
pub fn model_code_folder(model: &str) -> String {
    let model = model.replace('\\', "/");
    let stem = model.strip_suffix(".json").unwrap_or(&model);
    format!("{CODE_FOLDER}/{MODELS_CODE}/{stem}")
}

/// The folder in `code/` holding the libraries (spec issue 156, PR 3b-3): library `sorting`'s
/// version 2 is `code/lib/sorting/v2.wasm`, its sources frozen in `code/lib/sorting/v2/`.
pub const LIBRARIES: &str = "lib";

/// A library's folder, relative to the models folder.
pub fn library_folder(library: &str) -> String {
    format!("{CODE_FOLDER}/{LIBRARIES}/{library}")
}

/// A library version's module, relative to the models folder.
pub fn library_wasm(library: &str, version: u32) -> String {
    format!("{}/v{version}.wasm", library_folder(library))
}

/// Where a model names a code function, which says what it has to give back (ADR 0044): the type
/// `Function` of an attribute.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CodeUse {
    OnEntry,
    OnExit,
    Distribution,
    ProcessTime,
    OnChange,
    /// A hook of the model, before or after Init or Reset.
    Lifecycle,
}

impl CodeUse {
    /// What its function gives back.
    pub fn wants(self) -> Gives {
        match self {
            CodeUse::OnEntry | CodeUse::OnExit | CodeUse::OnChange | CodeUse::Lifecycle => Gives::Nothing,
            CodeUse::Distribution => Gives::Answer,
            CodeUse::ProcessTime => Gives::Value(Type::Time),
        }
    }

    /// The addition to the code interface a module must be built with to serve this use, if any.
    pub fn addition_needed(self) -> Option<u32> {
        match self {
            CodeUse::OnChange => Some(crabsim_code::OBSERVERS_ADDITION),
            CodeUse::ProcessTime => Some(crabsim_code::GIVES_ADDITION),
            CodeUse::OnEntry | CodeUse::OnExit | CodeUse::Lifecycle | CodeUse::Distribution => None,
        }
    }

    /// Why `function`, `<module>.<function>`, declared as `signature`, can't be named here by what
    /// it gives back. One of a module built before functions said so (`GIVES_ADDITION`) is taken
    /// as it always was, but for a process time, which older modules had none of.
    pub fn gives_problem(self, function: &str, signature: &Signature) -> Option<String> {
        let module = function.split_once('.').map_or(function, |(module, _)| module);
        let wants = self.wants();
        if signature.gives == wants || (signature.gives == Gives::Unknown && self != CodeUse::ProcessTime) {
            return None;
        }
        let needs = match self {
            CodeUse::OnEntry => "a function on entry acts and gives back nothing",
            CodeUse::OnExit => "a function on exit acts and gives back nothing",
            CodeUse::OnChange => "an observer's function acts and gives back nothing",
            CodeUse::Lifecycle => "a function of the model's own acts and gives back nothing",
            CodeUse::Distribution => "a distribution needs an Answer, such as `-> Answer`",
            CodeUse::ProcessTime => "a process time needs a Time, such as `-> Time`",
        };
        Some(match &signature.gives {
            Gives::Unknown => format!("what `{function}` gives back is unknown, as code module `{module}` was built before functions said so: build it again (build_code); {needs}"),
            Gives::Nothing => format!("`{function}` gives back nothing: {needs}"),
            Gives::Answer => format!("`{function}` gives back an Answer: {needs}"),
            Gives::Value(ty) => format!("`{function}` gives back {}: {needs}", crate::types::with_article(ty)),
        })
    }
}

/// The values given for a function's parameters as the code host reads them: a length, speed,
/// share or angle written with its unit, such as `"3 m/min"` or `"97%"`, as a number of its own
/// unit, the others as they are.
pub fn values_as_read(library: &Library, function: &str, with: &serde_json::Map<String, serde_json::Value>) -> serde_json::Map<String, serde_json::Value> {
    let signature = function.split_once('.').and_then(|(module, function)| library.module(module)?.function(function));
    let mut with = with.clone();
    for parameter in signature.into_iter().flat_map(|signature| &signature.parameters) {
        if let (Type::Length | Type::Speed | Type::Share | Type::Angle, Some(value)) = (&parameter.ty, with.get_mut(&parameter.name))
            && value.is_string()
            && let Some(number) = crate::types::read_number(&parameter.ty, value)
        {
            *value = number.into();
        }
    }
    with
}

/// Where a model's code modules are (`Model::code_files`), for what the model's file doesn't say of
/// the functions it calls.
#[derive(Debug, Clone)]
pub struct CodeFiles {
    /// The model's own code folder, if its path in the project is known.
    own: Option<TreeFolder>,
    /// The folder of the modules every model shares.
    shared: TreeFolder,
    /// The modules of the libraries it uses, by their names in the model, each the folder it is in
    /// and its file there.
    libraries: HashMap<String, (TreeFolder, String)>,
}

impl CodeFiles {
    /// The folder a module that is no library's is in: the model's own where it has it.
    fn folder_of(&self, module: &str) -> &TreeFolder {
        self.own.as_ref().filter(|own| own.has_file(&format!("{module}.wasm"))).unwrap_or(&self.shared)
    }

    /// The functions a module declares, read without compiling it. `None` if it isn't there or can't
    /// be read.
    pub(crate) fn declared_by(&self, module: &str) -> Option<Vec<Signature>> {
        let bytes = match self.libraries.get(module) {
            Some((folder, file)) => folder.read(file),
            None => self.folder_of(module).read(&format!("{module}.wasm")),
        };
        Library::declared_functions(&bytes.ok()?).ok()
    }
}

/// Loads `<name>.wasm` from a folder of code modules, a project's `code/` or a model's own, unless
/// `library` has it already.
pub fn load_module(library: &mut Library, folder: &TreeFolder, name: &str) -> Result<(), String> {
    if library.module(name).is_some() {
        return Ok(());
    }
    let bytes = folder.read(&format!("{name}.wasm")).map_err(|error| match error.kind() {
        std::io::ErrorKind::NotFound => format!("there is no code module `{name}`: no file code/{name}.wasm"),
        _ => format!("code/{name}.wasm can't be read: {error}"),
    })?;
    library.load_wasm(name, &bytes)
}

/// A call of code in the file, where it is and whose it is.
struct Named<'m> {
    call: &'m CodeCall,
    used: CodeUse,
    /// Its pointer, up to and including `code`.
    pointer: String,
    name: Option<String>,
    /// An observer's row's (ADR 0038): its module must have been built with observers' calls,
    /// and the function must take the `Change<T>` its attribute gives, if the attribute fits.
    observes: Option<Option<Type>>,
}

impl Model {
    /// Whether any hook names code.
    pub fn has_code(&self) -> bool {
        !self.code_calls().is_empty()
    }

    /// The code modules the hooks name, in the order first named.
    pub fn code_modules(&self) -> Vec<String> {
        let mut modules: Vec<String> = Vec::new();
        for named in self.code_calls() {
            if let Some((module, _)) = named.call.function.split_once('.')
                && !modules.iter().any(|known| known == module)
            {
                modules.push(module.to_string());
            }
        }
        modules
    }

    /// The code modules whose functions the model names where only one built with a later addition
    /// to the code interface serves, each with the addition it needs: an observer's (ADR 0038) and
    /// a process time's (ADR 0044). `code_problems` refuses one built before. Whether the module has
    /// the function isn't asked.
    pub fn additions_needed(&self) -> BTreeMap<String, u32> {
        let mut needed = BTreeMap::new();
        for named in self.code_calls() {
            let Some(addition) = named.used.addition_needed() else { continue };
            if let Some((module, _)) = named.call.function.split_once('.') {
                let most = needed.entry(module.to_string()).or_insert(addition);
                *most = addition.max(*most);
            }
        }
        needed
    }

    /// Every call of code where it is written, on classes, instances and the model, in file order.
    fn code_calls(&self) -> Vec<Named<'_>> {
        let mut calls = Vec::new();
        for (index, class) in self.classes.iter().enumerate() {
            let owner = format!("/classes/{index}");
            push_calls(&mut calls, &class.attributes, &owner, &class.name);
            if let Some(hook) = &class.attributes.on_change {
                let observes = self.resolve_class(&class.name).map(|resolved| Observes::of(&resolved));
                push_rows(&mut calls, &owner, &class.name, hook, observes.as_ref());
            }
        }
        for (index, instance) in self.instances.iter().enumerate() {
            let owner = format!("/instances/{index}");
            push_calls(&mut calls, &instance.attributes, &owner, &instance.name);
            if let Some(hook) = &instance.attributes.on_change {
                let observes = self.resolve(index).map(|resolved| Observes::of(&resolved));
                push_rows(&mut calls, &owner, &instance.name, hook, observes.as_ref());
            }
        }
        for (key, _, call) in self.hooks.each() {
            if let Some(call) = call {
                calls.push(Named { call, used: CodeUse::Lifecycle, pointer: format!("/hooks/{key}/code"), name: None, observes: None });
            }
        }
        calls
    }

    /// Where its code modules are, `model` being its path in `project`: each where
    /// [`Model::load_code`] loads it from.
    pub fn code_files(&self, project: impl Into<TreeFolder>, model: Option<&str>) -> CodeFiles {
        let project = project.into();
        let mut libraries: HashMap<String, (TreeFolder, String)> = self.libraries.iter().map(|(name, version)| (name.clone(), (project.clone(), library_wasm(name, *version)))).collect();
        libraries.extend(self.linked.iter().map(|linked| (linked.name_in_model.clone(), (linked.files.clone(), linked.wasm_file()))));
        CodeFiles { own: model.map(|model| project.folder(&model_code_folder(model))), shared: project.folder(CODE_FOLDER), libraries }
    }

    /// Loads the code modules the hooks name, with a problem where each one that can't be loaded
    /// is first named: a library the model names from its version in `code/lib/` (a problem at
    /// `/libraries/<name>` if that version isn't there, or the model's own code has a module of
    /// that name), else from the model's own code folder (`model_code_folder`) when `model`, its
    /// path in `project`, is given and the module is there, else from `code/`, shared by every
    /// model.
    pub fn load_code(&self, project: impl Into<TreeFolder>, model: Option<&str>) -> (Library, Vec<Problem>) {
        let project = project.into();
        let files = self.code_files(&project, model);
        let mut library = Library::new();
        let mut problems = Vec::new();
        // The libraries the model names at their versions, and with libraries linked (ADR 0040)
        // the ones they build on and kept versions, each the module named like it in the model,
        // `conveyors@3` for a kept version. Whether each is linked, and the entry that brings it.
        let mut wanted: Vec<(String, u32, bool, String)> = self.libraries.iter().map(|(name, version)| (name.clone(), *version, false, name.clone())).collect();
        for linked in &self.linked {
            let name = &linked.name_in_model;
            let brought_by = self.brought_by(name);
            match wanted.iter_mut().find(|(library, ..)| library == name) {
                Some(entry) => entry.2 = true,
                None => wanted.push((name.clone(), linked.library.version, true, brought_by)),
            }
            if linked.library.code.is_empty() {
                wanted.retain(|(library, ..)| library != name);
            }
        }
        for (name, version, linked, brought_by) in &wanted {
            let pointer = format!("/libraries/{}", escape(brought_by));
            if let Some(own) = &files.own
                && (own.has_file(&format!("{name}.wasm")) || own.has_folder(name))
            {
                problems.push(Problem { pointer, name: None, message: format!("the model's own code has a module `{name}` too, so `{name}.…` would be ambiguous: rename one") });
                continue;
            }
            let (folder, file) = &files.libraries[name];
            match folder.read(file) {
                Ok(bytes) => {
                    if let Err(message) = library.load_wasm(name, &bytes) {
                        problems.push(Problem { pointer, name: None, message });
                    }
                }
                Err(_) => {
                    let message = if !linked && project.has_folder(&format!("{}/v{version}", library_folder(name))) {
                        format!("library `{name}` version {version} isn't built yet: building the model's code builds it")
                    } else if *linked {
                        format!("library `{name}` version {version} has no built code module at {}", folder.place_of(file).display())
                    } else {
                        format!("there is no library `{name}` version {version} in {}", library_folder(name))
                    };
                    problems.push(Problem { pointer, name: None, message });
                }
            }
        }
        let calls = self.code_calls();
        for module in self.code_modules() {
            if self.library_version(&module).is_some() || self.linked.iter().any(|linked| linked.name_in_model == module) {
                continue;
            }
            if let Err(message) = load_module(&mut library, files.folder_of(&module), &module) {
                let named = calls.iter().find(|named| named.call.function.split_once('.').is_some_and(|(m, _)| m == module)).expect("a module is named");
                problems.push(Problem { pointer: format!("{}/function", named.pointer), name: named.name.clone(), message });
            }
        }
        (library, problems)
    }

    /// What is wrong with the hooks against the code: functions a module doesn't have, and
    /// parameter values that don't fit, each where it is written. A module the library lacks is
    /// a problem too.
    pub fn code_problems(&self, library: &Library) -> Vec<Problem> {
        let ids = self.instance_ids();
        let mut problems = Vec::new();
        for named in self.code_calls() {
            let module = named.call.function.split_once('.').and_then(|(module, function)| Some((library.module(module)?, function)));
            let found_before = problems.len();
            let at_function = |message: String| Problem { pointer: format!("{}/function", named.pointer), name: named.name.clone(), message };
            match (&named.observes, module) {
                // A module built before observers' rows would misread an observer's call (ADR 0038).
                (Some(_), Some((module, _))) if module.addition() < crabsim_code::OBSERVERS_ADDITION => {
                    problems.push(at_function(format!("code module `{}` was built before crabsim's observers gave old and new values, so its functions can't be an observer's: build it again against this crabsim's crabsim-guest (build_code)", module.name())));
                }
                (Some(Some(change)), Some((module, function))) => match module.function(function).map(|signature| signature.observes()) {
                    Some(None) => problems.push(at_function(format!(
                        "`{}` takes no change, so it can't be an observer's: the row's attribute gives a {}, which the function declares as a parameter, such as `change: {}`",
                        named.call.function,
                        observe::change_type_written(change),
                        observe::change_type_written(change)
                    ))),
                    Some(Some(takes)) if takes != change => problems.push(at_function(format!(
                        "`{}` takes a {}, but the row's attribute gives a {}: a row's function observes a value of its attribute's type",
                        named.call.function,
                        observe::change_type_written(takes),
                        observe::change_type_written(change)
                    ))),
                    _ => {}
                },
                (None, Some((module, function))) => {
                    if let Some(takes) = module.function(function).and_then(|signature| signature.observes()) {
                        problems.push(at_function(format!("`{}` takes a {}, which only an observer's row gives: call it from a row of `on_change`", named.call.function, observe::change_type_written(takes))));
                    }
                }
                _ => {}
            }
            // What a function takes is said first: with that wrong, it is the wrong function anyway.
            if problems.len() == found_before
                && let Some(message) = module.and_then(|(module, function)| named.used.gives_problem(&named.call.function, module.function(function)?))
            {
                problems.push(at_function(message));
            }
            if let Err(found) = bind_call(library, named.call, &ids) {
                for problem in found {
                    let pointer = match &problem.parameter {
                        Some(parameter) if named.call.with.contains_key(parameter) => format!("{}/with/{}", named.pointer, escape(parameter)),
                        Some(_) => format!("{}/with", named.pointer),
                        None => format!("{}/function", named.pointer),
                    };
                    problems.push(Problem { pointer, name: named.name.clone(), message: problem.message });
                }
            }
        }
        problems
    }

    fn instance_ids(&self) -> HashMap<&str, u32> {
        self.instances.iter().enumerate().map(|(id, instance)| (instance.name.as_str(), id as u32)).collect()
    }

    /// The model built with its code, which `library` holds: every hook bound to its function,
    /// each instance's hooks worked out through its classes. A model without code builds as
    /// `to_description` does.
    ///
    /// # Panics
    /// If the model has problems (`Model::load` and `check` report them).
    pub fn to_description_with_code(&self, library: Arc<Library>, options: Options) -> Result<ModelDescription, Vec<Problem>> {
        let problems = self.check();
        assert!(problems.is_empty(), "the model has problems: {problems:?}");
        let (mut description, crate::build::Ids { mu_classes, tables, classes, .. }) = crate::build::build_with_ids(self);
        if !self.has_code() {
            return Ok(description);
        }
        if !tables.is_empty() {
            description.set_csv_form(Arc::new(crate::code_files::CodeFilesForm::new(self, tables, classes)));
        }
        let problems = self.code_problems(&library);
        if !problems.is_empty() {
            return Err(problems);
        }
        let ids = self.instance_ids();
        // One hook function per call and its values, however many objects share it.
        let mut bindings: Vec<Binding> = Vec::new();
        let mut functions: HashMap<String, u32> = HashMap::new();
        let mut bind = |call: &CodeCall| -> u32 {
            let key = format!("{}{}", call.function, serde_json::Value::Object(call.with.clone()));
            *functions.entry(key).or_insert_with(|| {
                bindings.push(bind_call(&library, call, &ids).expect("checked above"));
                bindings.len() as u32 - 1
            })
        };
        let hook = |hook: &crate::CodeHook, bind: &mut dyn FnMut(&CodeCall) -> u32| Hook {
            function: bind(&hook.code),
            triggers: Triggers { front: hook.at.contains(&TriggerPoint::Front), booking_point: hook.at.contains(&TriggerPoint::BookingPoint), rear: hook.at.contains(&TriggerPoint::Rear) },
        };
        for index in 0..self.instances.len() {
            let resolved = self.resolve(index).expect("checked: every instance's chain of classes is sound");
            let attributes = &resolved.attributes;
            let mut hooks = ObjectHooks {
                on_entry: attributes.on_entry.as_ref().map(|on_entry| hook(on_entry, &mut bind)),
                on_exit: attributes.on_exit.as_ref().map(|on_exit| hook(on_exit, &mut bind)),
                ..ObjectHooks::default()
            };
            if let Some(DistributionStrategy::Code(code)) = &attributes.distribution {
                hooks.distribution = Some(bind(&code.code));
                hooks.distribution_on_entry = code.asked_on_entry;
            }
            hooks.process_time = attributes.process_time_code.as_ref().map(&mut bind);
            if let Some(on_change) = &attributes.on_change {
                let observer = self.engine_observer(on_change, &Observes::of(&resolved), &mut bind);
                hooks.on_change = Some(description.add_observer(observer));
            }
            if hooks != ObjectHooks::default() {
                description.set_object_hooks(index as u32, hooks);
            }
        }
        // Each MU kind gets its class's observer, one for each class however many kinds it has.
        let mut observers: HashMap<&str, Option<crabsim::ObserverId>> = HashMap::new();
        for (kind, class) in mu_classes.iter().enumerate() {
            let observer = *observers.entry(class.as_str()).or_insert_with(|| {
                let resolved = self.resolve_class(class)?;
                let on_change = resolved.attributes.on_change.as_ref()?;
                let observer = self.engine_observer(on_change, &Observes::of(&resolved), &mut bind);
                Some(description.add_observer(observer))
            });
            if observer.is_some() {
                description.set_mu_kind_observer(kind as crabsim::MuKindId, observer);
            }
        }
        for (_, moment, call) in self.hooks.each() {
            if let Some(call) = call {
                let function = bind(call);
                description.set_lifecycle_hook(moment, Some(function));
            }
        }
        let options = Options { mu_classes, attributes: self.attribute_table().names, ..options };
        let code = Code::new(library, bindings, &description, options).map_err(|message| vec![Problem { pointer: String::new(), name: None, message }])?;
        description.set_hooks(Box::new(code));
        Ok(description)
    }

    /// The model built with its code, loaded as `load_code` does: every problem with the code, or
    /// the description.
    pub fn to_description_in(&self, project: impl Into<TreeFolder>, model: Option<&str>, options: Options) -> Result<ModelDescription, Vec<Problem>> {
        let (library, problems) = self.load_code(project, model);
        if !problems.is_empty() {
            return Err(problems);
        }
        self.to_description_with_code(Arc::new(library), options)
    }
}

/// A call's function with its values.
fn bind_call(library: &Library, call: &CodeCall, ids: &HashMap<&str, u32>) -> Result<Binding, Vec<BindProblem>> {
    library.bind(&call.function, &values_as_read(library, &call.function, &call.with), &|name| ids.get(name).copied())
}

/// The calls of code an owner's own hooks make, its observer aside.
fn push_calls<'m>(calls: &mut Vec<Named<'m>>, attributes: &'m crate::Attributes, owner: &str, name: &str) {
    let mut push = |call: &'m CodeCall, used: CodeUse, key: &str| calls.push(Named { call, used, pointer: format!("{owner}/attributes/{key}/code"), name: Some(name.to_string()), observes: None });
    if let Some(hook) = &attributes.on_entry {
        push(&hook.code, CodeUse::OnEntry, "on_entry");
    }
    if let Some(hook) = &attributes.on_exit {
        push(&hook.code, CodeUse::OnExit, "on_exit");
    }
    if let Some(DistributionStrategy::Code(code)) = &attributes.distribution {
        push(&code.code, CodeUse::Distribution, "distribution");
    }
    if let Some(code) = &attributes.process_time_code {
        push(code, CodeUse::ProcessTime, "process_time");
    }
}

/// The calls an owner's observer's rows make, on what it observes when its chain is sound.
fn push_rows<'m>(calls: &mut Vec<Named<'m>>, owner: &str, name: &str, hook: &'m crate::ChangeHook, observes: Option<&Observes>) {
    let Some(observes) = observes else { return };
    for (pointer, call, change) in Model::observer_calls(owner, hook, observes) {
        calls.push(Named { call, used: CodeUse::OnChange, pointer, name: Some(name.to_string()), observes: Some(change) });
    }
}
