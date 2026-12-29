//! The chat panel's state (ADR 0031, spec issue 174): whether it shows, docked or out in a window
//! of its own and where that window was, what is typed in it, and what its keys do, with no egui
//! or Bevy types, so it is tested without a window. The conversation itself
//! is `crabsim_chat`'s, kept by the workspace, which starts the agent when the chat is first
//! opened.

/// The chat panel docked at the window's right edge, beside the tabs, or popped out into a window
/// of its own (spec issue 174, PR 4).
#[derive(Debug, Clone, Default)]
pub struct ChatPanel {
    shown: bool,
    /// It shows in a window of its own, the docked panel gone, rather than docked.
    out: bool,
    /// Where its own window was last, kept for the next time it pops out.
    place: Option<WindowPlace>,
    /// Whichever draws the chat next gives its field the keyboard: `t6`, or after a Stop.
    keyboard_wanted: bool,
    /// The window the chat is in is to come to the front, once.
    to_front: bool,
    /// What the user is typing.
    pub draft: String,
    /// The chat's field had the keyboard on the last frame, so an Esc is the chat's.
    pub had_keyboard: bool,
    /// Who holds the open model and the control offered for it, as the window last read them,
    /// for the header (`Editors::holder`, spec issue 297, PR 5); none with no model open.
    pub holder: Option<(String, crate::editing::EditAction)>,
    /// What the user is typing on each request card waiting for an answer, by the card's place in
    /// the conversation: what to change, or why they decline.
    pub comments: std::collections::HashMap<usize, String>,
    /// The card whose answer is being saved.
    pub answering: Option<usize>,
    /// Why the last thing asked of the chat wasn't done, for its own window, while it is out.
    pub refused: Option<String>,
    /// The chips the user took off the next message: the open model's name or an object's.
    taken_off: std::collections::HashSet<String>,
    /// The agent's messages with the open model's objects linked.
    pub links: Links,
    /// The install the user is asked to agree to: an agent from the picker, or an update.
    pub consent: Option<crabsim_chat::install::Plan>,
    /// An agent the registry doesn't list, typed as a command line in the picker, and why the last
    /// one typed couldn't start.
    pub command: String,
    pub command_refused: Option<String>,
    /// Where the earlier conversations show (spec issue 174, PR 5).
    list: List,
    /// The sidebar is folded to a strip.
    folded: bool,
    /// The sidebar's Context section is folded (spec issue 174, PR 6).
    context_folded: bool,
    /// How many earlier conversations the list shows.
    pub listed: usize,
    /// The conversation the window kept things for, by `Conversation::generation`.
    generation: u64,
}

/// Where the earlier conversations show (spec issue 174, PR 5).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum List {
    /// Only the header's Conversations button.
    #[default]
    Hidden,
    /// Across the chat's whole width, in place of the conversation.
    Across,
    /// In a sidebar at the chat's right edge, beside the conversation.
    Side,
}

/// How many earlier conversations the list shows at first, and how many more each More shows.
pub const LISTED: usize = 20;

/// The most objects `@` offers at once.
pub const AT_OFFERED: usize = 8;

/// The most of the agent's commands `/` offers at once: Copilot 1.0.117 offered 60 on the owner's
/// PC, their own skills among them.
pub const SLASH_OFFERED: usize = 12;

/// The most selected objects that go with a message, so selecting a whole model doesn't fill
/// the agent's context.
pub const ATTACHED_MOST: usize = 20;

/// The agent's messages with the open model's objects linked, kept so a message is linked again
/// only as it grows or the model changes.
#[derive(Debug, Clone, Default)]
pub struct Links {
    /// The model the names are of, by its file's hash.
    of: Option<String>,
    names: Vec<String>,
    /// By the entry's place: its text's length then, and its blocks with the names each links.
    linked: std::collections::HashMap<usize, (usize, Vec<(crate::markdown::Block, Vec<String>)>)>,
}

impl Links {
    /// The open model's objects by name, read again only when the model is another.
    pub fn names(&mut self, of: Option<&str>, names: impl FnOnce() -> Vec<String>) -> &[String] {
        if self.of.as_deref() != of {
            self.of = of.map(str::to_string);
            self.names = names();
            self.linked.clear();
        }
        &self.names
    }

    /// Forgets the messages linked, for another conversation's.
    pub fn forget(&mut self) {
        self.linked.clear();
    }

    /// The names as last read.
    pub fn cached(&self) -> &[String] {
        &self.names
    }

    /// The agent's message at `at` as blocks, each text with the objects it names linked.
    pub fn of_message(&mut self, at: usize, text: &str) -> &[(crate::markdown::Block, Vec<String>)] {
        let fresh = self.linked.get(&at).is_none_or(|(length, _)| *length != text.len());
        if fresh {
            let blocks = crate::markdown::blocks(text)
                .into_iter()
                .map(|block| match block {
                    crate::markdown::Block::Text(text) => {
                        let (linked, found) = crate::markdown::link_objects(&text, &self.names);
                        (crate::markdown::Block::Text(linked), found)
                    }
                    table => (table, Vec::new()),
                })
                .collect();
            self.linked.insert(at, (text.len(), blocks));
        }
        &self.linked[&at].1
    }
}

/// What Esc in the chat's field does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Escape {
    /// Stops the agent's turn, the cursor staying in the chat.
    Stop,
    /// Gives the keys back to the canvas.
    GiveBack,
}

impl ChatPanel {
    pub fn shown(&self) -> bool {
        self.shown
    }

    /// `t6`: shows the chat, with the cursor in it.
    pub fn open(&mut self) {
        self.shown = true;
    }

    /// `C`, or Hide: shows or hides the chat, the conversation going on either way, docked or out
    /// in its own window, wherever it was. Whether it shows now.
    pub fn toggle(&mut self) -> bool {
        self.shown = !self.shown;
        self.shown
    }

    /// Whether the chat is out in a window of its own, rather than docked, whether or not it shows.
    pub fn out(&self) -> bool {
        self.out
    }

    /// Whether the main window draws the chat docked beside the tabs.
    pub fn docked(&self) -> bool {
        self.shown && !self.out
    }

    /// Whether the chat's own window is open.
    pub fn window_open(&self) -> bool {
        self.shown && self.out
    }

    /// Pop out, in the shown chat's header: the chat shows in a window of its own, for a second
    /// screen, and the docked panel goes, giving the canvas its width back.
    pub fn pop_out(&mut self) {
        self.out = true;
    }

    /// What was asked of the chat was refused, which its own window says while it is out. Docked,
    /// the main window it is in does.
    pub fn refuse(&mut self, why: &str) {
        self.refused = self.out.then(|| why.to_string());
    }

    /// Closing the chat's own window, or Dock in its header, docks it back, still shown, the
    /// conversation going on.
    pub fn dock(&mut self) {
        self.out = false;
    }

    /// Where its own window was last.
    pub fn place(&self) -> Option<&WindowPlace> {
        self.place.as_ref()
    }

    /// Its own window is now at `place`.
    pub fn moved_to(&mut self, place: WindowPlace) {
        self.place = Some(place);
    }

    /// The chat as crabsim remembered it from the last window: out or docked, where its own
    /// window was, and its sidebar. Not shown before it is opened, since its agent starts only then.
    pub fn with_remembered(remembered: Remembered) -> ChatPanel {
        let list = if remembered.sidebar.is_some() { List::Side } else { List::Hidden };
        ChatPanel { out: remembered.out, place: remembered.place, list, folded: remembered.sidebar == Some(true), context_folded: remembered.context_folded, listed: LISTED, ..ChatPanel::default() }
    }

    /// What crabsim remembers of the chat for the next window.
    pub fn remembered(&self) -> Remembered {
        let sidebar = (self.list != List::Hidden).then_some(self.folded);
        Remembered { out: self.out, place: self.place.clone(), sidebar, context_folded: self.context_folded }
    }

    /// The header's Context button, for an agent that lists no earlier conversations: the sidebar
    /// with the Context section, or none.
    pub fn toggle_sidebar(&mut self) {
        self.list = if self.list == List::Side { List::Hidden } else { List::Side };
        self.folded = false;
    }

    /// Whether the sidebar's Context section is folded.
    pub fn context_folded(&self) -> bool {
        self.context_folded
    }

    /// Folds the sidebar's Context section, or opens it again.
    pub fn fold_context(&mut self) {
        self.context_folded = !self.context_folded;
    }

    /// Where the earlier conversations show.
    pub fn list(&self) -> List {
        self.list
    }

    /// The header's Conversations button: the list across the chat, or back to the conversation.
    pub fn toggle_list(&mut self) {
        self.list = match self.list {
            List::Across => List::Side,
            _ => List::Across,
        };
        self.folded = false;
        self.listed = self.listed.max(LISTED);
    }

    /// A conversation was chosen from the list: it opens, and the list shrinks to the sidebar.
    pub fn chose_conversation(&mut self) {
        if self.list == List::Across {
            self.list = List::Side;
        }
    }

    /// Whether the sidebar is folded to a strip.
    pub fn folded(&self) -> bool {
        self.folded
    }

    /// Folds the sidebar to a strip, or opens it again.
    pub fn fold(&mut self) {
        self.folded = !self.folded;
    }

    /// Forgets what was kept by an entry's place, such as a comment typed on a card, once another
    /// conversation shows: whether it did.
    pub fn follow(&mut self, generation: u64) -> bool {
        if self.generation == generation {
            return false;
        }
        self.generation = generation;
        self.comments.clear();
        self.links.forget();
        true
    }

    /// Asks whichever draws the chat next, docked or in its own window, to give its field the
    /// keyboard, the window it is in coming to the front.
    pub fn want_keyboard(&mut self) {
        self.keyboard_wanted = true;
        self.to_front = true;
    }

    /// Whether the chat's field is to take the keyboard, once.
    pub fn take_keyboard_wish(&mut self) -> bool {
        std::mem::take(&mut self.keyboard_wanted)
    }

    /// Whether the window the chat is in is to come to the front, once: its own window when it is
    /// out, which `t6` in the main window brings up, or the main window when it docked back.
    pub fn take_to_front(&mut self) -> bool {
        std::mem::take(&mut self.to_front)
    }

    /// What Esc in the chat's field does: while the agent works it stops its turn, as in Claude
    /// Code, and otherwise it gives the keys back to the canvas.
    pub fn escape(working: bool) -> Escape {
        if working { Escape::Stop } else { Escape::GiveBack }
    }

    /// Enter in the chat's field sends what is typed, which leaves it, or nothing when it is blank.
    /// The next message starts with every chip again.
    pub fn take_draft(&mut self) -> Option<String> {
        if self.draft.trim().is_empty() {
            return None;
        }
        self.taken_off.clear();
        Some(std::mem::take(&mut self.draft).trim().to_string())
    }

    /// What goes with the next message (spec issue 174, PR 2): the open model and the objects
    /// selected, but for the chips the user took off, and nothing with the agent's own command,
    /// which goes alone (`crabsim_chat::is_command`).
    pub fn attached(&self, model: Option<&str>, selected: &[String]) -> crabsim_chat::Attached {
        if crabsim_chat::is_command(&self.draft) {
            return crabsim_chat::Attached::default();
        }
        crabsim_chat::Attached {
            model: model.filter(|model| !self.taken_off.contains(*model)).map(str::to_string),
            objects: selected.iter().filter(|name| !self.taken_off.contains(*name)).take(ATTACHED_MOST).cloned().collect(),
        }
    }

    /// Takes a chip off the next message: the open model's name or an object's.
    pub fn take_off(&mut self, chip: &str) {
        self.taken_off.insert(chip.to_string());
    }

    /// Where an `@` being typed begins, at the end of the draft: at its start or after a space, so
    /// one inside a word, as in an address, isn't one.
    fn at_typed(&self) -> Option<usize> {
        let at = self.draft.rfind('@')?;
        let before = self.draft[..at].chars().next_back();
        let query = &self.draft[at + 1..];
        (before.is_none_or(char::is_whitespace) && !query.contains('\n')).then_some(at)
    }

    /// The objects `@` offers for what follows it, by name: those beginning with it first, then
    /// those holding it, each in the model's order, at most `AT_OFFERED`.
    pub fn at_candidates(&self, names: &[String]) -> Vec<String> {
        let Some(at) = self.at_typed() else { return Vec::new() };
        let query = self.draft[at + 1..].to_lowercase();
        let lower: Vec<String> = names.iter().map(|name| name.to_lowercase()).collect();
        let beginning = names.iter().zip(&lower).filter(|(_, name)| name.starts_with(&query));
        let holding = names.iter().zip(&lower).filter(|(_, name)| !name.starts_with(&query) && name.contains(&query));
        beginning.chain(holding).map(|(name, _)| name.clone()).take(AT_OFFERED).collect()
    }

    /// Writes the object chosen in place of the `@` being typed.
    pub fn complete_at(&mut self, name: &str) {
        if let Some(at) = self.at_typed() {
            self.draft.truncate(at);
            self.draft.push_str(name);
            self.draft.push(' ');
        }
    }

    /// The agent's own commands `/` at the start of the draft offers for what follows it, such as
    /// Copilot's `/model`: those beginning with it first, then those holding it, each in the
    /// agent's order, at most `SLASH_OFFERED`. Once something follows the name, no name holds it.
    pub fn slash_candidates(&self, commands: &[crabsim_chat::SlashCommand]) -> Vec<crabsim_chat::SlashCommand> {
        let Some(typed) = self.draft.strip_prefix('/') else { return Vec::new() };
        let typed = typed.to_lowercase();
        let beginning = commands.iter().filter(|command| command.name.to_lowercase().starts_with(&typed));
        let holding = commands.iter().filter(|command| !command.name.to_lowercase().starts_with(&typed) && command.name.to_lowercase().contains(&typed));
        beginning.chain(holding).take(SLASH_OFFERED).cloned().collect()
    }

    /// Writes the command chosen in place of the one being typed, ready for what it takes.
    pub fn complete_slash(&mut self, name: &str) {
        if self.draft.starts_with('/') {
            self.draft = format!("/{name} ");
        }
    }

    /// The messages a Stop gave back go into the field, before anything typed since.
    pub fn give_back(&mut self, back: String) {
        if back.is_empty() {
            return;
        }
        self.draft = if self.draft.trim().is_empty() { back } else { format!("{back}\n\n{}", self.draft) };
    }
}

/// The file in crabsim's own folder for the user (`crabsim_chat::install::Home`, beside
/// `agents.json`) where the window keeps what it remembers between windows: whether the chat was
/// out and where its own window was. Per user, not per models folder, as the agent chosen is.
pub const REMEMBERED_FILE: &str = "window.json";

/// What crabsim remembers of the chat between windows.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Remembered {
    /// The chat was out in a window of its own, so it opens out.
    pub out: bool,
    /// Where its own window was last.
    pub place: Option<WindowPlace>,
    /// The conversations sidebar showed, folded or not (spec issue 174, PR 5).
    pub sidebar: Option<bool>,
    /// The sidebar's Context section was folded (spec issue 174, PR 6).
    pub context_folded: bool,
}

impl Remembered {
    /// What `file` remembers, read leniently: anything missing or unreadable is as if nothing was
    /// remembered, so the chat opens docked.
    pub fn read(file: &std::path::Path) -> Remembered {
        let whole = read_whole(file);
        let sidebar = match whole["chat"]["sidebar"].as_str() {
            Some("folded") => Some(true),
            Some("open") => Some(false),
            _ => None,
        };
        let context_folded = whole["chat"]["context"].as_str() == Some("folded");
        Remembered { out: whole["chat"]["out"].as_bool().unwrap_or(false), place: place_in(&whole["chat"]), sidebar, context_folded }
    }

    /// Writes it into `file` as its `chat`, keeping whatever else the file holds.
    pub fn write(&self, file: &std::path::Path) -> Result<(), String> {
        let mut whole = read_whole(file);
        let mut chat = serde_json::json!({ "out": self.out });
        if let Some(folded) = self.sidebar {
            chat["sidebar"] = (if folded { "folded" } else { "open" }).into();
        }
        if self.context_folded {
            chat["context"] = "folded".into();
        }
        if let Some(place) = &self.place {
            put_place(&mut chat, place);
        }
        whole["chat"] = chat;
        write_whole(file, &whole)
    }
}

/// The file `REMEMBERED_FILE` as an object, read leniently: anything unreadable is an empty one.
pub(crate) fn read_whole(file: &std::path::Path) -> serde_json::Value {
    std::fs::read_to_string(file).ok().and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok()).filter(serde_json::Value::is_object).unwrap_or_else(|| serde_json::json!({}))
}

pub(crate) fn write_whole(file: &std::path::Path, whole: &serde_json::Value) -> Result<(), String> {
    if let Some(folder) = file.parent() {
        std::fs::create_dir_all(folder).map_err(|error| format!("crabsim couldn't make {}: {error}", folder.display()))?;
    }
    let text = serde_json::to_string_pretty(whole).expect("JSON values always serialise");
    std::fs::write(file, text).map_err(|error| format!("crabsim couldn't write {}: {error}", file.display()))
}

/// A window's place as an object of `REMEMBERED_FILE` holds it, none without all its numbers.
fn place_in(object: &serde_json::Value) -> Option<WindowPlace> {
    let whole = |key: &str| object[key].as_i64().and_then(|value| i32::try_from(value).ok());
    let size = |key: &str| object[key].as_f64().filter(|value| value.is_finite() && *value > 0.0).map(|value| value as f32);
    match (whole("x"), whole("y"), size("width"), size("height")) {
        (Some(x), Some(y), Some(width), Some(height)) => Some(WindowPlace { screen: object["screen"].as_str().map(str::to_string), x, y, width, height }),
        _ => None,
    }
}

fn put_place(object: &mut serde_json::Value, place: &WindowPlace) {
    object["screen"] = place.screen.clone().map_or(serde_json::Value::Null, serde_json::Value::String);
    object["x"] = place.x.into();
    object["y"] = place.y.into();
    object["width"] = place.width.into();
    object["height"] = place.height.into();
}

/// Where crabsim's own window called `key` in `file` was, such as the Status window's, `status`
/// (spec issue 172, PR 4), read leniently.
pub fn read_place(file: &std::path::Path, key: &str) -> Option<WindowPlace> {
    place_in(&read_whole(file)[key])
}

/// Writes where crabsim's own window called `key` is into `file`, keeping whatever else it holds.
pub fn write_place(file: &std::path::Path, key: &str, place: &WindowPlace) -> Result<(), String> {
    let mut whole = read_whole(file);
    let mut object = serde_json::json!({});
    put_place(&mut object, place);
    whole[key] = object;
    write_whole(file, &whole)
}

/// Where the chat's own window was: its screen, by the name the system gives it, its outer
/// top-left corner from that screen's, in physical pixels, and its size in logical points. Kept
/// relative to its screen, so it opens there again wherever that screen is now.
#[derive(Debug, Clone, PartialEq)]
pub struct WindowPlace {
    pub screen: Option<String>,
    pub x: i32,
    pub y: i32,
    pub width: f32,
    pub height: f32,
}

impl WindowPlace {
    /// The place of a window `width` by `height` whose outer top-left corner is at `x`, `y` on the
    /// whole desktop, on `screen`, its size in whole points.
    pub fn on(screen: &Screen, x: i32, y: i32, width: f32, height: f32) -> WindowPlace {
        WindowPlace { screen: screen.name.clone(), x: x - screen.x, y: y - screen.y, width: width.round(), height: height.round() }
    }
}

/// A screen, as the system gives it: its name, and where it is on the whole desktop and how large,
/// in physical pixels.
#[derive(Debug, Clone, PartialEq)]
pub struct Screen {
    pub name: Option<String>,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

/// Where the chat's own window opens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Placement {
    /// Its outer top-left corner here, on the whole desktop, in physical pixels.
    At { x: i32, y: i32 },
    /// Centred on the screen at this place in the list.
    CentredOn(usize),
    /// Wherever the system puts a new window.
    Automatic,
}

/// How much of the chat's window stays on its screen when it opens, from its outer top-left
/// corner, in physical pixels, so its title bar can be reached however the screen changed.
pub const REACHABLE: (i32, i32) = (120, 60);

/// How far beyond its screen's left or top edge the window's outer corner may be: Windows puts it
/// a few pixels beyond for a window snapped to the edge, its frame's invisible border.
const BEYOND_EDGE: i32 = 16;

/// Where the chat's own window opens, given where it was last, the screens there are now and
/// which of them the main window is on: where it was on its screen, found by its name, pulled
/// back only as far as its title bar needs; with no place or its screen gone, centred on a screen
/// other than the main window's, for the second screen the chat pops out for; with one screen,
/// where the system puts it.
pub fn placement(place: Option<&WindowPlace>, screens: &[Screen], main: Option<usize>) -> Placement {
    placement_or(place, screens, main, Placement::Automatic)
}

/// As `placement`, but with `alone` where no screen but the main window's is there to open on,
/// such as centred over the main window for the Status window (spec issue 172, PR 4).
pub fn placement_or(place: Option<&WindowPlace>, screens: &[Screen], main: Option<usize>, alone: Placement) -> Placement {
    let its_screen = place.and_then(|place| screens.iter().find(|screen| place.screen.is_some() && screen.name == place.screen).map(|screen| (place, screen)));
    if let Some((place, screen)) = its_screen {
        let x = place.x.clamp(-BEYOND_EDGE, (screen.width as i32 - REACHABLE.0).max(-BEYOND_EDGE));
        let y = place.y.clamp(-BEYOND_EDGE, (screen.height as i32 - REACHABLE.1).max(-BEYOND_EDGE));
        return Placement::At { x: screen.x + x, y: screen.y + y };
    }
    match main {
        Some(main) => (0..screens.len()).find(|&other| other != main).map_or(alone, Placement::CentredOn),
        None => alone,
    }
}

/// Where a window `size` large opens centred over the main window, whose outer top-left corner is
/// at `at` and which is `main` large, all in physical pixels.
pub fn centred_over(at: (i32, i32), main: (u32, u32), size: (u32, u32)) -> Placement {
    let x = at.0 + (main.0 as i32 - size.0 as i32) / 2;
    let y = at.1 + (main.1 as i32 - size.1 as i32) / 2;
    Placement::At { x, y }
}
