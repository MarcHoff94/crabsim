//! The bottom dock under the canvas (ADR 0037, spec issue 297, PR 4): its tabs, which is open,
//! whether it is folded to its row of tabs or maximized over the canvas, and its height, kept per
//! user in `window.json`, with no egui types, so it is tested without a window. `main.rs` draws it.
//!
//! The dock is where the user works on a model: what the model must do, its results, the folder's
//! runs and the log of its code. A click on the open tab folds the dock, a click on another opens
//! that one, and a double-click on a tab maximizes the dock over the canvas or restores it.

/// A tab of the dock.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DockTab {
    MustDo,
    Results,
    Runs,
    Log,
}

impl DockTab {
    pub const ALL: [DockTab; 4] = [DockTab::MustDo, DockTab::Results, DockTab::Runs, DockTab::Log];

    /// Its name on the tab.
    pub fn name(self) -> &'static str {
        match self {
            DockTab::MustDo => "What the model must do",
            DockTab::Results => "Results",
            DockTab::Runs => "Runs",
            DockTab::Log => "Log",
        }
    }

    /// What it holds, in a sentence, for the tab's hover text.
    pub fn hint(self) -> &'static str {
        match self {
            DockTab::MustDo => "The model's stages, the requests waiting for you and the lines agreed, with Verify and Validate.",
            DockTab::Results => "Throughput, lead times, the likely bottleneck and every object's shares of time, at shown time.",
            DockTab::Runs => "The runs kept in the results store, the open model's by default, each opening its results on a click.",
            DockTab::Log => "What the model's code wrote, up to shown time.",
        }
    }

    /// What the tab is for, a line or two for its ? (spec issue 297, PR 7).
    pub fn about(self) -> &'static str {
        match self {
            DockTab::MustDo => "The model's stages from draft to validated, the requests agents made that wait for your answer, and the lines agreed with what the latest check found. The next step says what to do now.",
            DockTab::Results => "The run's figures at shown time, the same an agent reads: throughput, lead times, the likely bottleneck with its neighbours as evidence and every object's shares of time. After five measuring periods each has a 95% interval.",
            DockTab::Runs => "The results store's runs, the open model's unless All models is ticked, an experiment's variants under its base. A click shows a run's results over its observations or an experiment's table, and a right-click labels, cancels or forgets it.",
            DockTab::Log => "The lines the model's code wrote, up to shown time. Save keeps them in logs/ in the models folder.",
        }
    }

    /// Its key in `window.json`.
    fn key(self) -> &'static str {
        match self {
            DockTab::MustDo => "must_do",
            DockTab::Results => "results",
            DockTab::Runs => "runs",
            DockTab::Log => "log",
        }
    }

    fn parse(key: &str) -> Option<DockTab> {
        DockTab::ALL.into_iter().find(|tab| tab.key() == key)
    }
}

/// The dock's state.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BottomDock {
    open: DockTab,
    folded: bool,
    maximized: bool,
    height: f32,
}

impl Default for BottomDock {
    fn default() -> BottomDock {
        BottomDock { open: DockTab::MustDo, folded: false, maximized: false, height: BottomDock::DEFAULT_HEIGHT }
    }
}

impl BottomDock {
    /// The dock's height to start with, and the least it can be dragged to, its row of tabs and a
    /// few lines.
    pub const DEFAULT_HEIGHT: f32 = 260.0;
    pub const LEAST: f32 = 120.0;

    /// The tab open, folded or not.
    pub fn open(&self) -> DockTab {
        self.open
    }

    pub fn folded(&self) -> bool {
        self.folded
    }

    pub fn maximized(&self) -> bool {
        self.maximized && !self.folded
    }

    pub fn height(&self) -> f32 {
        self.height
    }

    /// Whether `tab`'s contents show: what is read only for a tab shown is read while this holds.
    pub fn showing(&self, tab: DockTab) -> bool {
        !self.folded && self.open == tab
    }

    /// A click on `tab`: folds the dock when it is the one showing, and otherwise shows it.
    pub fn click(&mut self, tab: DockTab) {
        if self.showing(tab) {
            self.folded = true;
            self.maximized = false;
        } else {
            self.open = tab;
            self.folded = false;
        }
    }

    /// A double-click on `tab`: shows it, maximized over the canvas, or restores the dock when it
    /// is maximized already.
    pub fn double_click(&mut self, tab: DockTab) {
        let restoring = self.maximized();
        self.open = tab;
        self.folded = false;
        self.maximized = !restoring;
    }

    /// Shows `tab`, as a key or a link does, unfolding the dock, maximized or not as it was.
    pub fn show(&mut self, tab: DockTab) {
        self.open = tab;
        self.folded = false;
    }

    /// Sets the height dragged to, at least `LEAST`. Returns whether it changed.
    pub fn set_height(&mut self, height: f32) -> bool {
        let height = if height.is_finite() { height.max(BottomDock::LEAST) } else { BottomDock::DEFAULT_HEIGHT };
        let changed = (height - self.height).abs() >= 0.5;
        self.height = height;
        changed
    }

    /// The dock's state kept in `file` (`chat::REMEMBERED_FILE`), the default when it keeps none.
    /// It is never maximized when a window opens.
    pub fn read(file: &std::path::Path) -> BottomDock {
        let whole = crate::chat::read_whole(file);
        let kept = &whole["bottom_dock"];
        let mut dock = BottomDock::default();
        if let Some(open) = kept["open"].as_str().and_then(DockTab::parse) {
            dock.open = open;
        }
        dock.folded = kept["folded"].as_bool().unwrap_or(false);
        if let Some(height) = kept["height"].as_f64() {
            dock.set_height(height as f32);
        }
        dock
    }

    /// Keeps the dock's state in `file`, keeping whatever else it holds.
    pub fn write(&self, file: &std::path::Path) -> Result<(), String> {
        let mut whole = crate::chat::read_whole(file);
        whole["bottom_dock"] = serde_json::json!({ "open": self.open.key(), "folded": self.folded, "height": self.height });
        crate::chat::write_whole(file, &whole)
    }
}
