//! Operations the user switches on for agents (`Audience::Switched`, ADR 0040, spec issue 339,
//! PR A3): off by default, so an agent's tool list leaves them out and its calls are refused,
//! until the user switches one on, for every models folder, in crabsim's home. The window's
//! Settings and the CLI switch them with `switch_operation`.

use crate::error::OperationError;
use crate::{entry, Audience, Catalogue, Effect, Entry, Operation};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub(crate) fn entries() -> Vec<Entry> {
    vec![entry::<SwitchOperation>()]
}

/// Where the user's switch for `name` is kept: there, it is on.
fn switch_file(home: &Path, name: &str) -> PathBuf {
    home.join("switched-on").join(name)
}

/// Whether the user switched the operation `name` on for agents.
pub(crate) fn is_on(home: &Path, name: &str) -> bool {
    switch_file(home, name).is_file()
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SwitchOperationInput {
    /// The operation, one the user switches for agents, such as `list_libraries`.
    pub operation: String,
    /// On, agents have it; off, they don't.
    pub on: bool,
}

#[derive(Serialize, JsonSchema)]
pub struct SwitchOperationOutput {
    pub operation: String,
    pub on: bool,
}

pub struct SwitchOperation;

impl Operation for SwitchOperation {
    const NAME: &'static str = "switch_operation";
    const DESCRIPTION: &'static str = "For the user: switches an operation agents have only while the user lets them, such as `list_libraries`, on or off for every agent and models folder. An agent started after has it in its tool list; one running is refused its calls while it is off.";
    const EFFECT: Effect = Effect::Destructive;
    const AUDIENCE: Audience = Audience::User;
    type Input = SwitchOperationInput;
    type Output = SwitchOperationOutput;

    fn run(catalogue: &Catalogue, input: SwitchOperationInput) -> Result<SwitchOperationOutput, OperationError> {
        let switched: Vec<&str> = Catalogue::all_operations().iter().filter(|operation| operation.audience == Audience::Switched).map(|operation| operation.name).collect();
        if !switched.contains(&input.operation.as_str()) {
            return Err(OperationError::invalid_input(format!("`{}` isn't switched for agents: the operations that are, are {}", input.operation, switched.join(", "))));
        }
        let file = switch_file(catalogue.home(), &input.operation);
        let failed = |error: std::io::Error| OperationError::run_error(format!("{} can't be changed: {error}", file.display()));
        if input.on {
            std::fs::create_dir_all(file.parent().expect("a switch file has a folder")).map_err(failed)?;
            std::fs::write(&file, "switched on for agents by the user\n").map_err(failed)?;
        } else if file.exists() {
            std::fs::remove_file(&file).map_err(failed)?;
        }
        Ok(SwitchOperationOutput { operation: input.operation, on: input.on })
    }
}
