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
    pub fn take_draft(&mut self) -> Option<String> {
        if self.draft.trim().is_empty() {
            return None;
        }
        Some(std::mem::take(&mut self.draft).trim().to_string())
    }

    /// The messages a Stop gave back go into the field, before anything typed since.
    pub fn give_back(&mut self, back: String) {
        if back.is_empty() {
            return;
        }
        self.draft = if self.draft.trim().is_empty() { back } else { format!("{back}\n\n{}", self.draft) };
    }
}
