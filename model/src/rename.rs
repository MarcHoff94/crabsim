//! Renaming a class in a model held in memory (ADR 0040, spec issue 339, PR M3): every place
//! that names it, as the catalogue's `rename_class` does in a file. Linking a library prefixes its
//! classes' paths with its name, and upgrading applies the moves its versions recorded, so both
//! rename classes this way.

use crate::rules::{Line, TimeLine};
use crate::{Attributes, Choose, DistributionStrategy, Model, RequestState, UnloadChoose, WorkStep};

/// Renames `from` to `to` where `name` is it.
fn rename(name: &mut String, from: &str, to: &str) {
    if name == from {
        *name = to.to_string();
    }
}

fn rename_steps(plan: &mut Option<Vec<WorkStep>>, from: &str, to: &str) {
    for step in plan.iter_mut().flatten() {
        rename(&mut step.at, from, to);
    }
}

fn rename_distribution(strategy: &mut DistributionStrategy, from: &str, to: &str) {
    match strategy {
        DistributionStrategy::Rules(rules) => {
            for text in &mut rules.lines {
                if let Some(renamed) = Line::parse(text).ok().and_then(|line| line.renamed(from, to, true)) {
                    *text = renamed.text();
                }
            }
            rename_distribution(&mut rules.default, from, to);
        }
        DistributionStrategy::Code(code) => rename_distribution(&mut code.default, from, to),
        _ => {}
    }
}

impl Attributes {
    /// Renames the class or MU class `from` to `to` everywhere these attributes name it: the
    /// MU class a Source makes, work plans, a detour, cross conveyors' exits, an Assembly
    /// station's main MU and parts, a Disassembly station's unloading, and the lines of rules and
    /// process times by MU. A line that doesn't read is left for the model's check.
    pub fn rename_class(&mut self, from: &str, to: &str) {
        if let Some(class) = &mut self.mu_class {
            rename(class, from, to);
        }
        rename_steps(&mut self.work_plan, from, to);
        if let Some(values) = &mut self.mu_values {
            rename_steps(&mut values.work_plan, from, to);
        }
        if let Some(detour) = &mut self.detour {
            rename(detour, from, to);
        }
        for names in self.exits.iter_mut().flat_map(|exits| exits.values_mut()) {
            names.iter_mut().for_each(|name| rename(name, from, to));
        }
        if let Some(Choose::Class(class)) = &mut self.main {
            rename(class, from, to);
        }
        for part in self.parts.iter_mut().flatten() {
            if let Choose::Class(class) = &mut part.choose {
                rename(class, from, to);
            }
        }
        for line in self.unload.iter_mut().flatten() {
            if let UnloadChoose::Class(class) = &mut line.choose {
                rename(class, from, to);
            }
        }
        if let Some(strategy) = &mut self.distribution {
            rename_distribution(strategy, from, to);
        }
        for text in self.process_time_rules.iter_mut().flatten() {
            if let Some(renamed) = TimeLine::parse(text).ok().and_then(|line| line.renamed(from, to, true)) {
                *text = renamed.text();
            }
        }
    }
}

impl Model {
    /// Renames the class or MU class `from` to `to`, moving it when `to` is another path,
    /// wherever the model names it: its own name, classes' parents, instances' classes, every
    /// attribute that names a class, and the lines of expectations and of waiting requests'
    /// drafts. An answered request's drafts are its record and stay as they were. A class of a
    /// library the model uses is renamed too, so upgrading can apply a library's moves.
    pub fn rename_class(&mut self, from: &str, to: &str) {
        // A line naming a class with no `every` or `mean` is about an MU class (ADR 0036), unless
        // an instance has the name, which the line is then about.
        let mu_class = !self.instances.iter().any(|instance| instance.name == from);
        for class in &mut self.classes {
            rename(&mut class.name, from, to);
            rename(&mut class.parent, from, to);
            class.attributes.rename_class(from, to);
        }
        for instance in &mut self.instances {
            rename(&mut instance.class, from, to);
            instance.attributes.rename_class(from, to);
        }
        let rename_line = |text: &mut String| {
            let Ok(check) = crate::expect::Check::parse(text) else { return };
            let renamed = check.renamed(from, to, true);
            let renamed = match (mu_class, renamed) {
                (true, Some(renamed)) => Some(renamed.renamed_mu_class(from, to).unwrap_or(renamed)),
                (true, None) => check.renamed_mu_class(from, to),
                (false, renamed) => renamed,
            };
            if let Some(renamed) = renamed {
                *text = renamed.text();
            }
        };
        for expectation in &mut self.expectations {
            rename_line(&mut expectation.text);
        }
        for request in self.requests.iter_mut().filter(|request| request.state == RequestState::Waiting) {
            for line in request.drafts.iter_mut().filter_map(|draft| draft.line.as_mut()) {
                rename_line(&mut line.text);
            }
        }
    }
}

/// Gives a call of the code module `from` the module `to`: `from.<function>` becomes
/// `to.<function>`.
fn rename_call(call: &mut crate::CodeCall, from: &str, to: &str) {
    if let Some((module, function)) = call.function.split_once('.')
        && module == from
    {
        call.function = format!("{to}.{function}");
    }
}

fn rename_module_in(strategy: &mut DistributionStrategy, from: &str, to: &str) {
    match strategy {
        DistributionStrategy::Rules(rules) => rename_module_in(&mut rules.default, from, to),
        DistributionStrategy::Code(code) => {
            rename_call(&mut code.code, from, to);
            rename_module_in(&mut code.default, from, to);
        }
        _ => {}
    }
}

impl Attributes {
    /// Renames the code module `from` to `to` in every call these attributes make: hooks on entry
    /// and exit, distribution by code and observers' rows (ADR 0040, PR M4: a kept version's
    /// module is `conveyors@3`).
    pub fn rename_module(&mut self, from: &str, to: &str) {
        for hook in [&mut self.on_entry, &mut self.on_exit].into_iter().flatten() {
            rename_call(&mut hook.code, from, to);
        }
        if let Some(strategy) = &mut self.distribution {
            rename_module_in(strategy, from, to);
        }
        for row in self.on_change.iter_mut().flat_map(|hook| hook.rows.iter_mut()) {
            if let crate::RowCall::Code(call) = &mut row.call {
                rename_call(call, from, to);
            }
        }
    }
}

impl Model {
    /// Renames the code module `from` to `to` in every call the classes and instances make.
    pub(crate) fn rename_module(&mut self, from: &str, to: &str) {
        if from == to {
            return;
        }
        for class in &mut self.classes {
            class.attributes.rename_module(from, to);
        }
        for instance in &mut self.instances {
            instance.attributes.rename_module(from, to);
        }
    }
}
