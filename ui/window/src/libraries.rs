//! The Libraries panel (ADR 0040, spec issue 339, F3): one tree of the open model's own classes,
//! MU classes and code in their folders, crabsim's built-in classes, and each library the model
//! uses with its version, a badge when a newer one is installed, and its dependencies under it.
//! It works out the rows, what folds, where a class dragged onto a folder lands, and the names
//! that tell two classes of one name apart. A library the user edits, in this model's draft of it
//! (F4), has its folders and classes changed as the model's own are. Plain Rust, tested without a
//! window; `window.rs` draws the rows and does what is asked of them.

use crate::code_window::{CodeKey, Listed};
use crabsim_catalogue::Catalogue;
use crabsim_model::{built_in_parent, folder_of, own_name, Model, BUILT_IN_CLASSES, BUILT_IN_MU_CLASS, PATH_SEPARATOR, VERSION_MARK};
use std::collections::{BTreeSet, HashMap, HashSet};

/// The default library's name.
pub const BUILT_IN: &str = "crabsim";

/// Something in the tree that folds, by which the panel remembers whether it is open.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Node {
    /// This model.
    Model,
    /// crabsim's built-in classes.
    BuiltIn,
    /// A library the model uses, by its name in the model.
    Library(String),
    /// A folder, by its path in the model, a library's starting with the library's name.
    Folder(String),
    /// A code module: its name, whether it is the model's own, and a library's version.
    Module(String, bool, Option<u32>),
    /// The modules shared in `code/`, until they are read in as libraries.
    SharedCode,
}

impl Node {
    /// Whether it is open until the user folds or unfolds it: a library another needs, a
    /// library's folders and every module start folded, so the panel opens short.
    fn open_at_first(&self, needed: bool, own: bool) -> bool {
        match self {
            Node::Model | Node::BuiltIn => true,
            Node::Library(_) => !needed,
            Node::Folder(_) => own,
            Node::Module(..) | Node::SharedCode => false,
        }
    }
}

/// Which nodes the user folded or unfolded from how they start.
#[derive(Debug, Clone, Default)]
pub struct Folds(HashSet<Node>);

impl Folds {
    pub fn toggle(&mut self, node: &Node) {
        if !self.0.remove(node) {
            self.0.insert(node.clone());
        }
    }

    fn is_open(&self, node: &Node, at_first: bool) -> bool {
        at_first != self.0.contains(node)
    }
}

/// What a row of the tree is.
#[derive(Debug, Clone, PartialEq)]
pub enum RowKind {
    /// This model, where the model's own classes and code are.
    Model,
    /// crabsim, the default library.
    BuiltIn,
    /// A library at its version, with the newest installed when that is newer. `needed_by` says
    /// which library brings it, when the model doesn't name it itself.
    Library { version: u32, newer: Option<u32>, needed_by: Option<String>, about: String, editing: Editing },
    /// A folder, which a class can be dropped on when it is the model's own or a draft's.
    Folder { whose: Whose, empty: bool },
    Class { mu: bool, whose: Whose, set_here: bool },
    /// A code module, with why it can't run if so. It `publishes` as a library when it is the
    /// model's own, with its source.
    Module { problem: Option<String>, publishes: bool },
    SharedCode,
    /// A module's source file, which opens in a code window.
    File(CodeKey),
    /// Files past those listed.
    MoreFiles,
}

/// Whose a class is, which says what can be done to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Whose {
    /// The model's own: renamed, moved and removed.
    Model,
    /// A built-in, whose values the model may set for itself.
    BuiltIn,
    /// A library's, read-only in the model.
    Library,
    /// Of a library the user edits in this model's draft of it: changed as the model's own are.
    Draft,
}

impl Whose {
    /// Whether it is renamed, moved and removed here.
    pub fn changes(self) -> bool {
        matches!(self, Whose::Model | Whose::Draft)
    }
}

/// How a library stands to being edited in this model.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Editing {
    /// It isn't, for the model doesn't name it itself, or it is a version kept beside another.
    No,
    /// "Edit in library" would open it.
    Offered,
    /// The user opened it: the first change makes this model's draft of it.
    Opened,
    /// The model has a draft of it, and uses that.
    Draft,
}

/// How the library `name`, as the model names it, stands to being edited, given the drafts the
/// model has and the libraries the user opened for editing.
pub fn editing(model: &Model, name: &str, drafts: &BTreeSet<String>, opened: &BTreeSet<String>) -> Editing {
    // Only a version the model itself names can be published again from its draft.
    if name.contains(VERSION_MARK) || model.library_version(name).is_none() {
        Editing::No
    } else if drafts.contains(name) {
        Editing::Draft
    } else if opened.contains(name) {
        Editing::Opened
    } else {
        Editing::Offered
    }
}

/// One row of the tree as the panel draws it, top to bottom.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub depth: usize,
    pub kind: RowKind,
    /// What the row says: a class's or folder's own name.
    pub name: String,
    /// A class's or folder's path in the model, shown on hover, and what is asked for by.
    pub path: String,
    /// What folds it and whether it is open, when it has something under it.
    pub fold: Option<(Node, bool)>,
}

/// Everything the tree is made from.
pub struct Contents<'a> {
    /// The open model: none leaves only the code shared in `code/`.
    pub model: Option<&'a Model>,
    /// The code modules, as the code listing gives them.
    pub code: &'a [Listed],
    /// The newest version installed of each library the model names, by the library's name.
    pub newest: &'a HashMap<String, u32>,
    /// The libraries the model has a draft of.
    pub drafts: &'a BTreeSet<String>,
    /// The libraries the user opened for editing.
    pub opened: &'a BTreeSet<String>,
}

/// The rows showing, given what is folded.
pub fn rows(contents: &Contents, folds: &Folds) -> Vec<Row> {
    let mut tree = Tree { contents, folds, rows: Vec::new() };
    if let Some(model) = contents.model {
        tree.own(model);
        tree.built_ins(model);
        for linked in model.linked.iter().filter(|linked| linked.needed_by.is_none()) {
            tree.library(model, linked, 0);
        }
    }
    tree.shared_code();
    tree.rows
}

struct Tree<'a> {
    contents: &'a Contents<'a>,
    folds: &'a Folds,
    rows: Vec<Row>,
}

/// Sorts names as a person reads them, whatever their case.
fn by_name(name: &str) -> (String, String) {
    (name.to_lowercase(), name.to_string())
}

impl Tree<'_> {
    /// Adds a row that folds, and says whether what is under it shows.
    fn folding(&mut self, depth: usize, kind: RowKind, name: String, path: String, node: Node, holds: bool) -> bool {
        let needed = matches!(&kind, RowKind::Library { needed_by: Some(_), .. });
        let own = matches!(&kind, RowKind::Folder { whose: Whose::Model, .. });
        let open = self.folds.is_open(&node, node.open_at_first(needed, own));
        self.rows.push(Row { depth, kind, name, path, fold: holds.then_some((node, open)) });
        holds && open
    }

    fn own(&mut self, model: &Model) {
        let classes: Vec<&str> = model.own_classes().filter(|class| !class.refines_built_in()).map(|class| class.name.as_str()).collect();
        let folders = model.folders();
        let code: Vec<&Listed> = self.contents.code.iter().filter(|module| module.own).collect();
        let holds = !(classes.is_empty() && folders.is_empty() && code.is_empty());
        if self.folding(0, RowKind::Model, "This model".into(), String::new(), Node::Model, holds) {
            self.folder(model, None, 1, &folders, &classes, Whose::Model);
            for module in code {
                self.module(module, 1);
            }
        }
    }

    /// What is directly in `folder` (the top when `None`): its folders, then its classes, then its
    /// MU classes, each by name.
    fn folder(&mut self, model: &Model, folder: Option<&str>, depth: usize, folders: &[String], classes: &[&str], whose: Whose) {
        let mut inside: Vec<&String> = folders.iter().filter(|path| folder_of(path) == folder).collect();
        inside.sort_by_key(|path| by_name(own_name(path)));
        for path in inside {
            let below = format!("{path}{PATH_SEPARATOR}");
            let empty = !classes.iter().any(|class| class.starts_with(&below)) && !folders.iter().any(|other| other.starts_with(&below));
            let kind = RowKind::Folder { whose, empty };
            if self.folding(depth, kind, own_name(path).to_string(), path.clone(), Node::Folder(path.clone()), !empty) {
                self.folder(model, Some(path), depth + 1, folders, classes, whose);
            }
        }
        let mut here: Vec<(bool, &str)> = classes.iter().filter(|class| folder_of(class) == folder).map(|class| (model.is_mu_class(class), *class)).collect();
        here.sort_by_key(|(mu, class)| (*mu, by_name(own_name(class))));
        for (mu, class) in here {
            self.class(model, class, mu, whose, depth);
        }
    }

    fn class(&mut self, model: &Model, path: &str, mu: bool, whose: Whose, depth: usize) {
        let set_here = whose == Whose::BuiltIn && model.own_classes().any(|class| class.name == path && class.refines_built_in());
        self.rows.push(Row { depth, kind: RowKind::Class { mu, whose, set_here }, name: own_name(path).to_string(), path: path.to_string(), fold: None });
    }

    fn built_ins(&mut self, model: &Model) {
        if self.folding(0, RowKind::BuiltIn, BUILT_IN.into(), String::new(), Node::BuiltIn, true) {
            for class in BUILT_IN_CLASSES.into_iter().filter(|class| built_in_parent(class).is_none()) {
                self.class(model, class, class == BUILT_IN_MU_CLASS, Whose::BuiltIn, 1);
                for derived in BUILT_IN_CLASSES.into_iter().filter(|derived| built_in_parent(derived) == Some(class)) {
                    self.class(model, derived, false, Whose::BuiltIn, 2);
                }
            }
        }
    }

    /// A library with its folders, classes and code, and under them the libraries it brings.
    fn library(&mut self, model: &Model, linked: &crabsim_model::LinkedLibrary, depth: usize) {
        // A library can't build on itself, but a tree must end whatever it is given.
        if depth > 32 {
            return;
        }
        let name = linked.name_in_model.as_str();
        let library = &linked.library;
        let classes: Vec<&str> = model.classes.iter().filter(|class| class.library.as_deref() == Some(name)).map(|class| class.name.as_str()).collect();
        let folders: Vec<String> = library.all_folders().iter().map(|folder| format!("{name}{PATH_SEPARATOR}{folder}")).collect();
        let code: Vec<&Listed> = self.contents.code.iter().filter(|module| module.version == Some(library.version) && module.module == library.name).collect();
        let brings: Vec<&crabsim_model::LinkedLibrary> = model.linked.iter().filter(|other| other.needed_by.as_deref() == Some(name)).collect();
        // Only a version the model itself names, and not one kept beside it, is upgraded.
        let newer = (model.library_version(name) == Some(library.version)).then(|| self.contents.newest.get(&library.name).copied()).flatten().filter(|newest| *newest > library.version);
        let editing = editing(model, name, self.contents.drafts, self.contents.opened);
        let whose = if matches!(editing, Editing::Opened | Editing::Draft) { Whose::Draft } else { Whose::Library };
        let kind = RowKind::Library { version: library.version, newer, needed_by: linked.needed_by.clone(), about: about_library(library, linked.needed_by.as_deref()), editing };
        let holds = !(classes.is_empty() && folders.is_empty() && code.is_empty() && brings.is_empty());
        if self.folding(depth, kind, library.name.clone(), name.to_string(), Node::Library(name.to_string()), holds) {
            self.folder(model, Some(name), depth + 1, &folders, &classes, whose);
            for module in code {
                self.module(module, depth + 1);
            }
            for brought in brings {
                self.library(model, brought, depth + 1);
            }
        }
    }

    fn shared_code(&mut self) {
        let shared: Vec<&Listed> = self.contents.code.iter().filter(|module| !module.own && module.version.is_none()).collect();
        if !shared.is_empty() && self.folding(0, RowKind::SharedCode, "Shared code".into(), String::new(), Node::SharedCode, true) {
            for module in shared {
                self.module(module, 1);
            }
        }
    }

    fn module(&mut self, module: &Listed, depth: usize) {
        let files = module.files();
        let publishes = module.own && module.version.is_none() && files.iter().any(|file| file.starts_with("src/"));
        let node = Node::Module(module.module.clone(), module.own, module.version);
        if self.folding(depth, RowKind::Module { problem: module.problem.clone(), publishes }, module.module.clone(), String::new(), node, !files.is_empty()) {
            for file in files {
                self.rows.push(Row { depth: depth + 1, kind: RowKind::File(module.key(file)), name: file.to_string(), path: String::new(), fold: None });
            }
            if module.more_sources {
                self.rows.push(Row { depth: depth + 1, kind: RowKind::MoreFiles, name: "more files than listed".into(), path: String::new(), fold: None });
            }
        }
    }
}

/// A library's hover text: its description, who brings it, and what it builds on.
fn about_library(library: &crabsim_model::Library, needed_by: Option<&str>) -> String {
    let mut lines: Vec<String> = library.description.iter().cloned().collect();
    if let Some(by) = needed_by {
        lines.push(format!("{} builds on it.", shown_library(by, None)));
    }
    if !library.libraries.is_empty() {
        let on: Vec<String> = library.libraries.iter().map(|(name, version)| format!("{name} v{version}")).collect();
        lines.push(format!("Builds on {}.", on.join(", ")));
    }
    if lines.is_empty() {
        lines.push(format!("A library this model uses, at version {}.", library.version));
    }
    lines.join("\n")
}

/// A library's name in the model as the window says it: `conveyors v3` for the kept version
/// `conveyors@3`, and otherwise its name, with `version` if given.
pub fn shown_library(name_in_model: &str, version: Option<u32>) -> String {
    match (name_in_model.split_once(VERSION_MARK), version) {
        (Some((name, kept)), _) => format!("{name} v{kept}"),
        (None, Some(version)) => format!("{name_in_model} v{version}"),
        (None, None) => name_in_model.to_string(),
    }
}

/// The path a class or folder gets when it is dropped on `folder`, the model's top when `None`:
/// `None` when it is there already, or a folder is dropped on itself or into its own folders.
pub fn dropped_on(path: &str, folder: Option<&str>) -> Option<String> {
    if folder_of(path) == folder || folder.is_some_and(|folder| folder == path || folder.starts_with(&format!("{path}{PATH_SEPARATOR}"))) {
        return None;
    }
    Some(in_folder(folder, own_name(path)))
}

/// The folder a row takes what is dragged from `dragged` into: the model's top as `Some(None)`,
/// or `None` where the row takes nothing. What is the model's own stays in the model, and what is
/// in a library's draft in that library. `library` is the one the dragged thing is in, if any.
pub fn takes<'r>(row: &'r Row, library: Option<&str>) -> Option<Option<&'r str>> {
    let here = |whose: Whose| match library {
        None => whose == Whose::Model,
        Some(library) => whose == Whose::Draft && row.path.split(PATH_SEPARATOR).next() == Some(library),
    };
    match &row.kind {
        RowKind::Model if library.is_none() => Some(None),
        RowKind::Library { editing: Editing::Opened | Editing::Draft, .. } if library == Some(row.path.as_str()) => Some(Some(&row.path)),
        RowKind::Folder { whose, .. } if here(*whose) => Some(Some(&row.path)),
        RowKind::Class { whose, .. } if here(*whose) => Some(folder_of(&row.path)),
        _ => None,
    }
}

/// The path typed for something in `library`'s draft: `typed_path`, a path of its own being from
/// the library's top, whether or not it begins with the library's name.
pub fn typed_path_in(library: &str, folder: Option<&str>, typed: &str) -> String {
    let path = typed_path(folder, typed);
    if path.starts_with(&format!("{library}{PATH_SEPARATOR}")) { path } else { in_folder(Some(library), &path) }
}

/// The path a name typed for something in `folder` stands for: the name in that folder, or a path
/// of its own from the model's top when it holds a `/`, one beginning with `/` naming the top.
pub fn typed_path(folder: Option<&str>, typed: &str) -> String {
    let typed = typed.trim();
    if typed.contains(PATH_SEPARATOR) {
        return typed.trim_start_matches(PATH_SEPARATOR).to_string();
    }
    in_folder(folder, typed)
}

fn in_folder(folder: Option<&str>, name: &str) -> String {
    folder.map_or_else(|| name.to_string(), |folder| format!("{folder}{PATH_SEPARATOR}{name}"))
}

/// Each class of `paths` as the window names it where they appear together (ADR 0040): its own
/// name, and where two share one, as much of its path or its library's version as tells them
/// apart, such as `Robot (Welding)` or `Pallet (conveyors v3)`.
pub fn names_apart(model: &Model, paths: &[&str]) -> Vec<String> {
    let mut called: HashMap<&str, Vec<&str>> = HashMap::new();
    for path in paths.iter().copied().collect::<BTreeSet<_>>() {
        called.entry(own_name(path)).or_default().push(path);
    }
    paths
        .iter()
        .map(|path| {
            let name = own_name(path);
            let namesakes = &called[name];
            if namesakes.len() < 2 {
                return name.to_string();
            }
            // Whose it is, if no namesake is the same one's, else its folder too.
            let whose = whose(model, path, namesakes);
            let alone = namesakes.iter().filter(|other| self::whose(model, other, namesakes) == whose).count() == 1;
            let apart = if alone { whose } else { with_folder(model, path, whose) };
            format!("{name} ({apart})")
        })
        .collect()
}

/// The library `path` is of as the window says it, with its version where another version of it
/// has a namesake too, or `this model` or `crabsim`.
fn whose(model: &Model, path: &str, namesakes: &[&str]) -> String {
    let Some(linked) = model.library_of(path) else {
        return if BUILT_IN_CLASSES.contains(&path) { BUILT_IN.to_string() } else { "this model".to_string() };
    };
    let versions: BTreeSet<u32> = namesakes.iter().filter_map(|other| model.library_of(other)).filter(|other| other.library.name == linked.library.name).map(|other| other.library.version).collect();
    if versions.len() > 1 { format!("{} v{}", linked.library.name, linked.library.version) } else { linked.library.name.clone() }
}

/// `whose` with the class's folder inside it: `robots/Welding`, or `Welding` alone for the
/// model's own.
fn with_folder(model: &Model, path: &str, whose: String) -> String {
    let Some(folder) = folder_of(path) else { return whose };
    match model.library_of(path) {
        Some(linked) => folder.strip_prefix(linked.name_in_model.as_str()).map_or_else(|| whose.clone(), |inside| format!("{whose}{inside}")),
        None => folder.to_string(),
    }
}

/// The class `class` derives from and the classes deriving straight from it, by path, which its
/// window links to. A class refining a built-in one is that one, so it has no parent of its own.
pub fn family(model: &Model, class: &str) -> (Option<String>, Vec<String>) {
    let of_the_model = model.class(class).filter(|found| !found.refines_built_in()).map(|found| found.parent.clone());
    let parent = of_the_model.or_else(|| built_in_parent(class).map(str::to_string));
    let mut derived: Vec<String> = model.classes.iter().filter(|other| other.parent == class && !other.refines_built_in()).map(|other| other.name.clone()).collect();
    derived.sort_by_key(|path| by_name(own_name(path)));
    let built_in = BUILT_IN_CLASSES.into_iter().filter(|other| built_in_parent(other) == Some(class)).map(str::to_string);
    let derived = built_in.chain(derived).collect();
    (parent, derived)
}

/// The newest version installed of each of the libraries `named` by the model at `path`.
pub fn newest(catalogue: &Catalogue, path: &str, named: &[String]) -> HashMap<String, u32> {
    let of = |library: &String| {
        let read = catalogue.call("get_library", serde_json::json!({ "path": path, "library": library })).ok()?;
        let newest = read["installed"].as_array()?.iter().filter_map(serde_json::Value::as_u64).max()?;
        Some((library.clone(), newest as u32))
    };
    named.iter().filter_map(of).collect()
}
