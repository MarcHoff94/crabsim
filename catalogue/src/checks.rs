//! What a model file, a library draft or a layout is checked for before it is saved, by the purpose
//! of the change (ADR 0048, spec issue 475): [`Purpose::checks`] is the one table of it. A new
//! check is a column there, and a new way to change a file a row.
//!
//! What each check looks for is told where it is made: `agreeing.rs`, `layout_rules.rs`,
//! `wrong_types.rs` and `edit::refuse_never_right`. The window's rule that a change adds no new
//! problem comes beside these, from `edit::Rule`.

use crate::error::OperationError;
use crate::{Catalogue, ModelProblem};
use crabsim_model::Model;
use serde_json::Value;

/// Why a file is changed.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Purpose {
    /// A model or its draft of a library is changed by a change operation or run_commands.
    Change,
    /// A model is written whole.
    Write,
    /// A file changed outside crabsim is adopted as it is.
    Adopt,
    /// A change is undone or redone.
    Step,
    /// A layout is made or changed.
    Layout,
    /// A model or layout file is deleted.
    Delete,
    /// The user answers a request, has the model use a library version or throws its draft of one
    /// away. Using a library and publishing a draft need the model they give valid besides.
    Answer,
    /// A file of a model's own code or of a draft's is written, stepped or adopted.
    Code,
    /// A model or layout file is copied to where there is none.
    Copy,
}

/// Who a check holds.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Who {
    Nobody,
    /// Agents, but for one whose profile gives it the user's rights over the agreed lines.
    Agents,
    Everyone,
}

/// Who each check holds in a change of one purpose.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct Checks {
    /// What the user agreed or answered, and another agent's requests. Of a layout, its hall once
    /// a model with agreed layout rules stands in it.
    pub agreed: Who,
    /// The layout rules agreed for the model.
    pub layout_rules: Who,
    /// A new connection that can never be right.
    pub never_right: Who,
    /// A new value of the wrong type.
    pub wrong_types: Who,
    /// A new one that a scenario gives an attribute of the user's own.
    pub in_scenarios: Who,
}

impl Purpose {
    pub(crate) const fn checks(self) -> Checks {
        use Who::{Agents, Everyone, Nobody};
        let (agreed, layout_rules, never_right, wrong_types, in_scenarios) = match self {
            Purpose::Change | Purpose::Write => (Agents, Agents, Everyone, Everyone, Everyone),
            // A value of the wrong type comes in on purpose, and is among the problems listed: an
            // agent refused here couldn't mend it either.
            Purpose::Adopt => (Agents, Agents, Agents, Nobody, Nobody),
            Purpose::Step => (Agents, Agents, Nobody, Nobody, Nobody),
            Purpose::Layout | Purpose::Delete => (Agents, Nobody, Nobody, Nobody, Nobody),
            // Only the user answers, and a copy has nothing agreed to lose.
            Purpose::Answer | Purpose::Code | Purpose::Copy => (Nobody, Nobody, Nobody, Nobody, Nobody),
        };
        Checks { agreed, layout_rules, never_right, wrong_types, in_scenarios }
    }

    /// What a refusal calls the change.
    const fn what(self) -> &'static str {
        match self {
            Purpose::Change => "these changes",
            Purpose::Write => "this text",
            Purpose::Adopt => "the file as it is now",
            Purpose::Step => "this step",
            Purpose::Layout => "this layout",
            Purpose::Delete => "deleting it",
            Purpose::Answer => "this answer",
            Purpose::Code => "this code",
            Purpose::Copy => "this copy",
        }
    }
}

/// Names the change behind a refusal, for an operation that makes several at once.
pub(crate) trait Blame {
    /// On each problem the change that made it, `of` finding such problems in what a model file
    /// holds.
    fn problems(&self, _problems: &mut [ModelProblem], _of: &dyn Fn(&Value, &Model) -> Vec<(Option<String>, String)>) {}

    /// The first change after which the model `breaks` something.
    fn first(&self, _breaks: &dyn Fn(&Model) -> bool) -> Option<String> {
        None
    }

    /// Which change touched what the user agreed, as words to add to the refusal.
    fn agreed(&self) -> String {
        String::new()
    }
}

/// For one change, which needs no name.
pub(crate) struct OneChange;

impl Blame for OneChange {}

/// The checks of one change of the file at `path`.
#[derive(Clone, Copy)]
pub(crate) struct Checker<'a> {
    pub catalogue: &'a Catalogue,
    pub path: &'a str,
    pub purpose: Purpose,
    /// An agent makes it with the user's rights over the agreed lines, by its profile.
    pub for_user: bool,
}

impl Checker<'_> {
    fn holds(&self, who: Who) -> bool {
        match who {
            Who::Nobody => false,
            Who::Agents => !self.for_user && !self.catalogue.source().is_user(),
            Who::Everyone => true,
        }
    }

    /// Refuses what the change adds that is never saved: a connection that can never be right and
    /// values of the wrong type. `before` and `after` are the model, read as far as it can be,
    /// the first only when it is needed, `had` gives the file before as JSON, and `new` is the file after if it has problems, which
    /// a valid one has none of these among. With `new_problems_refused`, the caller refuses
    /// a value of the wrong type with every other new problem.
    pub(crate) fn values<'b>(&self, before: impl Fn() -> Option<&'b Model>, had: impl Fn() -> Option<Value>, after: &Model, new: Option<&Value>, new_problems_refused: bool, blame: &dyn Blame) -> Result<(), OperationError> {
        use crate::wrong_types::{refuse, refuse_in_scenarios, told_in_scenarios, wrong_values};
        let (checks, what) = (self.purpose.checks(), self.purpose.what());
        if new.is_some() && self.holds(checks.never_right) {
            crate::edit::refuse_never_right(before(), after, what)?;
        }
        if self.holds(checks.in_scenarios) {
            refuse_in_scenarios(|| before().cloned(), after, what).map_err(|mut error| {
                blame.problems(&mut error.problems, &|_, read| told_in_scenarios(read));
                error
            })?;
        }
        if let Some(new) = new.filter(|_| !new_problems_refused && self.holds(checks.wrong_types)) {
            let had = before().and_then(|before| Some(wrong_values(&had()?, before))).unwrap_or_default();
            refuse(&had, wrong_values(new, after), what).map_err(|mut error| {
                blame.problems(&mut error.problems, &|json, read| wrong_values(json, read).into_iter().map(|wrong| (wrong.name, wrong.message)).collect());
                error
            })?;
        }
        Ok(())
    }

    /// Refuses a model that breaks an agreed layout rule at once, or moves in the hall one is
    /// judged against. `before` is asked for only when it is needed, `None` for a new file.
    pub(crate) fn layout_rules<'b>(&self, before: impl FnOnce() -> Option<&'b Model>, after: &Model, blame: &dyn Blame) -> Result<(), OperationError> {
        if !self.holds(self.purpose.checks().layout_rules) {
            return Ok(());
        }
        let Some(before) = before() else { return Ok(()) };
        crate::layout_rules::guard(self.catalogue, self.path, before, after, |breaks| blame.first(breaks))
    }

    /// The checks of a step of undo or redo, from the text of the file `before` to the one `after`.
    /// The model is read with its library drafts as they are: they are put back after it.
    pub(crate) fn step(&self, before: &str, after: &str) -> Result<(), OperationError> {
        self.agreed(Some(before), Some(after), &OneChange)?;
        if !self.holds(self.purpose.checks().layout_rules) {
            return Ok(());
        }
        let read = |text: &str| crate::libraries::load_what_can_be_read(self.catalogue, Some(self.path), text).0;
        let before = read(before);
        self.layout_rules(|| Some(&before), &read(after), &OneChange)
    }

    /// Refuses what the user agreed being touched, by the texts of the file: `None` for no file.
    pub(crate) fn agreed(&self, before: Option<&str>, after: Option<&str>, blame: &dyn Blame) -> Result<(), OperationError> {
        if !self.holds(self.purpose.checks().agreed) {
            return Ok(());
        }
        crate::agreeing::guard(self.catalogue, self.path, before, after).map_err(|mut error| {
            if error.kind == crate::ErrorKind::Agreed {
                error.message += &blame.agreed();
            }
            error
        })
    }
}
