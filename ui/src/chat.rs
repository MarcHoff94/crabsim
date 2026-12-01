//! The chat panel's state (ADR 0031, spec issue 174): whether it shows, what is typed in it, and
//! what its keys do, with no egui types, so it is tested without a window. The conversation itself
//! is `crabsim_chat`'s, kept by the workspace, which starts the agent when the chat is first
//! opened.

/// The chat panel docked at the window's right edge, beside the tabs.
#[derive(Debug, Clone, Default)]
pub struct ChatPanel {
    shown: bool,
    /// What the user is typing.
    pub draft: String,
    /// The chat's field had the keyboard on the last frame, so an Esc is the chat's.
    pub had_keyboard: bool,
    /// What the user is typing on each request card waiting for an answer, by the card's place in
    /// the conversation: what to change, or why they decline.
    pub comments: std::collections::HashMap<usize, String>,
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
}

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

    /// `C`, or Hide: shows or hides the chat, the conversation going on either way. Whether it
    /// shows now.
    pub fn toggle(&mut self) -> bool {
        self.shown = !self.shown;
        self.shown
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
