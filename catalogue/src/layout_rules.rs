//! Layout rules through the operations (ADR 0046, spec issue 416, PR L8): expectations about the
//! model itself, such as `model.curves = 0`, which the model crate reads and judges without a run.
//! Here they are judged after a change and for the status, an agent is refused a change against an
//! agreed one that breaks at once, a curve or an MU class's size, and what an agreed rule is judged
//! against is kept from agents: the hall of the layout and where the model stands in it. Otherwise
//! an agent could move the pillar instead of the station.
//!
//! The user may break any rule, which then shows as not met.
//!
//! Cost: nothing for a model without a layout rule, and nothing in the window's own changes, which
//! judges the rules itself. Otherwise only what the rules are about is worked out, once for each
//! version of the model and its layout.

use crate::error::{ErrorKind, OperationError};
use crate::Catalogue;
use crabsim_model::expect::Verdict;
use crabsim_model::layout::layout_path;
use crabsim_model::{LayoutFigure, LayoutJudgement, LayoutRule, LinePlace, Model};
use schemars::JsonSchema;
use serde::Serialize;
use std::sync::{Arc, Mutex};

/// What crabsim found of a layout rule in the model as it is.
#[derive(Clone, Default, Serialize, JsonSchema)]
pub struct LayoutRuleStatus {
    /// What the model has, such as `3`, `2904 m²` or an MU class's sizes, `1.8 m, 0.6 m`. Left out
    /// where it can't be told, and while the model has problems.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub found: Option<String>,
    /// Why it isn't met, naming the first objects that break it, or why it can't be told.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
}

/// A model's layout rules as judged, each by its place in the file.
#[derive(Default)]
pub(crate) struct Judged(Vec<(LinePlace, LayoutJudgement)>);

impl Judged {
    pub(crate) fn at(&self, place: LinePlace) -> Option<&LayoutJudgement> {
        self.0.iter().find(|(judged, _)| *judged == place).map(|(_, judgement)| judgement)
    }

    /// The agreed rules, by their place among the expectations.
    fn agreed(&self) -> impl Iterator<Item = (usize, &LayoutJudgement)> {
        self.0.iter().filter_map(|(place, judgement)| match place {
            LinePlace::Agreed(index) => Some((*index, judgement)),
            LinePlace::Draft { .. } => None,
        })
    }
}

/// Judges the layout rules of `model`, a valid one whose text in canonical form has the hash
/// `hash`, those of waiting requests too. The last few are kept: the window reads the status
/// every few seconds, and overlaps on a large model take a good part of a second.
pub(crate) fn judged(catalogue: &Catalogue, model: &Model, hash: &str) -> Arc<Judged> {
    const KEPT: usize = 8;
    type Known = Vec<((String, String), Arc<Judged>)>;
    static KNOWN: Mutex<Known> = Mutex::new(Vec::new());
    let rules: Vec<LayoutRule> = model.lines().iter().filter_map(|line| LayoutRule::parse(&line.expectation.text)?.ok()).collect();
    if rules.is_empty() {
        return Arc::default();
    }
    let models = catalogue.folder().root();
    // Only what is out of place is about the layout, whose file changes without the model's.
    let stands = model.layout.as_ref().filter(|_| rules.iter().any(|rule| rule.figure == LayoutFigure::OutOfPlace));
    let layout_text = stands.map(|stands| std::fs::read_to_string(layout_path(models, &stands.name)).unwrap_or_default()).unwrap_or_default();
    let key = (hash.to_string(), crate::edit::hash(&layout_text));
    // A library's draft changes without the model's text.
    let keep = model.libraries.is_empty();
    let known = || KNOWN.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if keep && let Some((_, judged)) = known().iter().find(|(known, _)| *known == key) {
        return judged.clone();
    }
    let layout = stands.and_then(|_| model.layout_in(models).ok().flatten());
    let lines = model.lines();
    let judged = Arc::new(Judged(model.judge_layout_rules(layout.as_ref()).into_iter().map(|judgement| (lines[judgement.index].place, judgement)).collect()));
    if keep {
        let mut known = known();
        if known.len() >= KEPT {
            known.remove(0);
        }
        known.push((key, judged.clone()));
    }
    judged
}

/// The agreed layout rules the valid `model` doesn't meet, a sentence each, for the answer to a
/// change. `hash` is as for `judged`. The window judges them itself.
pub(crate) fn not_met(catalogue: &Catalogue, model: &Model, hash: &str) -> Vec<String> {
    if catalogue.source() == crate::Source::Ui {
        return Vec::new();
    }
    judged(catalogue, model, hash)
        .agreed()
        .filter(|(_, judgement)| judgement.verdict != Verdict::Met)
        .map(|(index, judgement)| {
            let line = &model.expectations[index];
            format!("{} {}", line.id, unmet(&line.text, judgement.found.as_deref(), judgement.why.as_deref()))
        })
        .collect()
}

/// That the rule `text` isn't met, with what was found and why, or can't be judged.
pub(crate) fn unmet(text: &str, found: Option<&str>, why: Option<&str>) -> String {
    let why = why.map(|why| format!(": {why}")).unwrap_or_default();
    match found {
        Some(found) => format!("`{text}` isn't met, found {found}{why}"),
        None => format!("`{text}` can't be judged{why}"),
    }
}

// ---------- What an agent may not do ----------

/// Refuses an agent a change of the model at `path` from `before` to `after`, each read with its
/// libraries as far as it can be, against an agreed layout rule: one that breaks at once and isn't
/// met by it, unless it was as bad before, or, once any is agreed, standing elsewhere in a hall.
/// `blame` names the change that made it, given what tells whether a model breaks one.
pub(crate) fn guard(catalogue: &Catalogue, path: &str, before: &Model, after: &Model, blame: impl Fn(&dyn Fn(&Model) -> bool) -> Option<String>) -> Result<(), OperationError> {
    if catalogue.source().is_user() || !has_agreed(before) {
        return Ok(());
    }
    let broken = broken(before, after);
    if !broken.is_empty() {
        let first = |model: &Model| !self::broken(before, model).is_empty();
        let by = blame(&first).map(|change| format!(" {change} does.")).unwrap_or_default();
        let (it, them) = if broken.len() == 1 { ("it", "it") } else { ("they", "them") };
        return Err(OperationError::new(
            ErrorKind::Agreed,
            format!(
                "this would break what the user agreed about the layout of `{path}`: {}.{by} Nothing was changed. Build it so that {it} hold{}, or if that can't be, propose a request (add_request) with your reason whose draft replaces or removes {them}, and ask the user to answer it",
                broken.join("; "),
                if broken.len() == 1 { "s" } else { "" },
            ),
        ));
    }
    if before.layout != after.layout
        && let Some(stands) = &before.layout
        && before.layout_in(catalogue.folder().root()).ok().flatten().is_some_and(|layout| !layout.hall.is_empty())
    {
        return Err(OperationError::new(
            ErrorKind::Agreed,
            format!(
                "`{path}` has layout rules the user agreed, so only the user changes where it stands in the layout `{}`, or has it stand in another. Move the objects instead, or tell the user what should change and why. Nothing was changed",
                stands.name
            ),
        ));
    }
    Ok(())
}

/// Whether the user agreed a layout rule in `model`.
fn has_agreed(model: &Model) -> bool {
    model.expectations.iter().any(|line| line.is_layout_rule())
}

/// The agreed rules of `before` that break at once and that `after` doesn't meet, nor was as far
/// from before, each with what is wrong. Both may have problems, and are judged as far as they
/// were read: what one leaves out shows in the change that mends it.
fn broken(before: &Model, after: &Model) -> Vec<String> {
    let at_once = |model: &Model| -> Vec<(String, String, LayoutJudgement)> {
        let of_it = |text: &str| matches!(LayoutRule::parse(text), Some(Ok(rule)) if rule.figure.refused_at_once());
        let mut model = model.clone();
        model.expectations.retain(|line| of_it(&line.text));
        model.requests.clear();
        let judged = model.judge_layout_rules(None);
        judged.into_iter().map(|judgement| (model.expectations[judgement.index].id.clone(), model.expectations[judgement.index].text.clone(), judgement)).collect()
    };
    let now = at_once(after);
    if now.iter().all(|(_, _, now)| now.verdict == Verdict::Met) {
        return Vec::new();
    }
    let was = at_once(before);
    now.into_iter()
        .filter(|(id, _, now)| now.verdict != Verdict::Met && was.iter().any(|(known, _, was)| known == id && (was.verdict == Verdict::Met || now.off_by > was.off_by + 1e-9)))
        .map(|(id, text, now)| {
            let why = now.why.or(now.found.map(|found| format!("it would be {found}")));
            format!("{id} `{text}`{}", why.map(|why| format!(", since {why}")).unwrap_or_default())
        })
        .collect()
}

/// Refuses an agent a change of the layout at `path`, whose text is `before`, to `after`, `None`
/// for deleting it, once its hall is known and a model with an agreed layout rule stands in it.
pub(crate) fn guard_layout(catalogue: &Catalogue, path: &str, before: Option<&str>, after: Option<&str>) -> Result<(), OperationError> {
    let Some(before) = before else { return Ok(()) };
    let read = |text: &str| crabsim_model::load_layout_what_can_be_read(text).0;
    let was = read(before);
    if catalogue.source().is_user() || was.hall.is_empty() || after.is_some_and(|after| read(after) == was) {
        return Ok(());
    }
    let models = crate::layouts::agreed_standing_in(catalogue, path)?;
    if models.is_empty() {
        return Ok(());
    }
    let named = crate::edit::quoted(&models);
    Err(OperationError::new(
        ErrorKind::Agreed,
        format!(
            "{named} {} in the layout `{path}` and {} layout rules the user agreed, so only the user changes it. Tell the user what should change and why, or propose it as a layout of its own: copy it (copy_model), change the copy (set_layout), and ask the user to have {named} stand in that. Nothing was changed",
            if models.len() == 1 { "stands" } else { "stand" },
            if models.len() == 1 { "has" } else { "have" },
        ),
    ))
}
