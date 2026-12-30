//! crabsim's MCP server: every operation of the catalogue as a tool, over stdio, on one models
//! folder or crabsim file. It only translates between MCP and the catalogue, so it has no logic of its own: see
//! `docs/design/operation-catalogue.md`.
//!
//! ```text
//! crabsim-mcp --models C:/Users/me/crabsim-models
//! crabsim-mcp --file "C:/Users/me/Seat line.crabsim"
//! ```

use clap::Parser;
use crabsim_catalogue::{Catalogue, Effect, OutOfDate, Settings, Source};
use rmcp::model::{
    CallToolRequestParams, InitializeRequestParams, InitializeResult, CallToolResponse, CallToolResult, ContentBlock, Implementation, JsonObject, ListToolsResult,
    PaginatedRequestParams, ServerCapabilities, ServerConfig, Tool, ToolAnnotations,
};
use rmcp::service::RequestContext;
use rmcp::{ErrorData, RoleServer, ServerHandler, ServiceExt};
use serde_json::Value;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;

#[derive(Parser, Debug)]
#[command(name = "crabsim-mcp", about = "crabsim's MCP server over stdio: validate, manage and run models, and read their results")]
struct Opts {
    /// The models folder: the only place crabsim's operations touch. It must not hold source
    /// code, such as a Cargo.toml, a .git or .rs files.
    #[arg(long, required_unless_present = "file", conflicts_with = "file")]
    models: Option<PathBuf>,
    /// Or the crabsim file, such as `Seat line.crabsim`, which holds models, results and history in
    /// one (ADR 0049). Drafts and pictures lie in a folder of its own on this computer.
    #[arg(long)]
    file: Option<PathBuf>,
    /// How long an agent's right to change a model file, or its place waiting for one, lasts
    /// unused, such as `10min`, `600s` or `10:00`.
    #[arg(long, default_value = "10:00", value_parser = timeout)]
    edit_timeout: std::time::Duration,
    /// The name this agent goes by, in place of the one its harness gives, as crabsim's chat
    /// sets it in the agent's `CRABSIM_AGENT`, so the CLI in its shell is the same agent (ADR 0033).
    #[arg(long)]
    agent: Option<String>,
    /// The agent profile whose first message and crabsim operations the agent gets, from the
    /// models folder's `agent/profiles/`, the user's crabsim folder's, or crabsim's own (ADR 0035).
    #[arg(long, default_value = crabsim_catalogue::DEFAULT_PROFILE)]
    profile: String,
    /// Only these of crabsim's operations, separated by commas, in place of those the profile
    /// gives, as crabsim's chat narrows it for a profile's `tools`.
    #[arg(long, value_delimiter = ',')]
    operations: Option<Vec<String>>,
}

fn timeout(typed: &str) -> Result<std::time::Duration, String> {
    crabsim::time::parse_time(typed)
        .map(|time| std::time::Duration::from_millis(time.as_millis()))
        .ok_or_else(|| "not a time: write it as 600s, 10min, 10:00 or 600 for seconds".to_string())
}

/// How an agent uses its drafts folder, after its path (spec issue 251).
const DRAFTS: &str = "save a model or a list a script of yours writes there and load it with an operation's `file`, rather than reading it into your context and sending it again.";

/// Where a crabsim file has what the first message names in the models folder's `.crabsim`.
const IN_FILE: &str = "This project is one crabsim file, not a folder: `.crabsim/` stands for the folder two above your drafts folder.";

/// What the instructions say while a crabsim file's own texts for agents wait for the user's yes,
/// without a word of theirs (spec issue 478 F7).
const TEXTS_WAIT: &str = "This file brings guidance, skills or profiles for agents that this computer hasn't seen. You get them only once the user has looked at them in crabsim and said yes: tell the user that they wait.";

struct Server {
    catalogue: Arc<Catalogue>,
    /// The name was given with `--agent`, so the harness's doesn't replace it.
    named: bool,
    /// The agent's name once known, from `--agent` or the harness, which names its drafts folder.
    name: std::sync::Mutex<Option<String>>,
    tools: Vec<Tool>,
    /// The operations the agent may call, those its tools offer: all of everyone's unless its
    /// profile or `--operations` narrows them, and those it names given only by a profile.
    allowed: Vec<String>,
    /// The instructions for agents: the first message, with a warning first when this build is out
    /// of date (ADR 0035).
    instructions: String,
}

/// What to say when the server was built from another commit than its source checkout is at now
/// (`OutOfDate`): `cargo test` and `cargo build` at the root never build this one.
fn staleness(out_of_date: Option<OutOfDate>) -> Option<String> {
    out_of_date.map(|out_of_date| {
        format!(
            "{} Tell the user to stop this server and rebuild it with `cargo build --release -p crabsim-mcp`.",
            out_of_date.warning("crabsim-mcp")
        )
    })
}

impl Server {
    /// The instructions, with the agent's drafts folder: its own path once its name is known, or
    /// where it is.
    fn instructions(&self) -> String {
        let drafts = self.catalogue.folder().crabsim_folder().join(crabsim_catalogue::DRAFTS_FOLDER);
        let known = self.name.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).clone();
        let folder = match (known, self.catalogue.drafts_folder()) {
            (Some(_), Some(folder)) => folder.display().to_string(),
            _ => format!("{}{}<your name>, your name being the one your claims show", drafts.display(), std::path::MAIN_SEPARATOR),
        };
        with_drafts(&self.instructions, &folder)
    }

    /// The harness's name for the agent, unless `--agent` gave one.
    fn name_from_harness(&self, name: &str) {
        if self.named {
            return;
        }
        self.catalogue.set_client_name(name);
        *self.name.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(name.to_string());
    }

    /// The server for `profile`, its operations narrowed to `operations` if given; refused, saying
    /// why, for a profile there is none of or one with problems, or an operation an agent hasn't.
    fn new(catalogue: Catalogue, agent: Option<&str>, profile: &str, operations: Option<Vec<String>>) -> Result<Server, String> {
        if let Some(name) = agent {
            catalogue.set_client_name(name);
        }
        let Some(profile) = catalogue.profile(profile) else {
            let names: Vec<_> = catalogue.profiles().into_iter().map(|profile| profile.name).collect();
            let waiting = match catalogue.texts_waiting() {
                0 => "",
                _ => ". The crabsim file brings texts for agents that wait for the user's yes, which `crabsim unseen` shows",
            };
            return Err(format!("there is no agent profile `{profile}`: there are {}{waiting}", names.join(", ")));
        };
        if !profile.problems.is_empty() {
            return Err(format!("the agent profile `{}` can't be used: {}", profile.name, profile.problems.join("; ")));
        }
        let allowed = match operations {
            Some(names) => crabsim_catalogue::Operations::Named(names.into_iter().map(|name| name.trim().to_string()).filter(|name| !name.is_empty()).collect::<Vec<_>>()),
            None => profile.operations.clone(),
        };
        if let crabsim_catalogue::Operations::Named(names) = &allowed {
            let known: Vec<_> = catalogue.operations().filter(|operation| !operation.user_only).map(|operation| operation.name).collect();
            if let Some(unknown) = names.iter().find(|name| *name != "all" && !known.contains(&name.as_str())) {
                return Err(format!("`{unknown}` isn't one of crabsim's operations an agent has"));
            }
            if names.is_empty() {
                return Err("`--operations` names none of crabsim's operations".to_string());
            }
        }
        // The operations given only to an agent whose profile names them (spec issue 353, PR E4),
        // such as the agreed-lines ones, which the catalogue refuses other agents.
        let given: Vec<String> = catalogue.operations().filter(|operation| operation.audience == crabsim_catalogue::Audience::Profile && allowed.gives(operation.name, operation.audience)).map(|operation| operation.name.to_string()).collect();
        catalogue.give_operations(&given);
        // The user's own operations, such as revoking an agent's claim, are never offered to an
        // agent (ADR 0011, ADR 0013), nor those its profile leaves out.
        let tools: Vec<Tool> = catalogue
            .operations()
            .filter(|operation| allowed.gives(operation.name, operation.audience))
            // One the user switches for agents only while it is on (ADR 0040), as the server starts.
            .filter(|operation| operation.audience != crabsim_catalogue::Audience::Switched || catalogue.switched_on(operation.name))
            .map(|operation| {
                let annotations = match operation.effect {
                    Effect::ReadOnly => ToolAnnotations::new().read_only(true).open_world(false),
                    Effect::Additive => ToolAnnotations::new().read_only(false).destructive(false).open_world(false),
                    Effect::Destructive => ToolAnnotations::new().read_only(false).destructive(true).open_world(false),
                };
                let tool = Tool::new(operation.name, operation.description, Arc::new(object(&operation.agent_input_schema))).with_annotations(annotations);
                // One with an image answers with content alone (`answer`), which an output schema
                // would have a client refuse.
                match operation.gives_image {
                    true => tool,
                    false => tool.with_raw_output_schema(Arc::new(object(&operation.output_schema))),
                }
            })
            .collect();
        // The files the first message points at, written for an agent with file tools (issue 58).
        if let Err(error) = crabsim_catalogue::write_format_files(catalogue.folder()) {
            eprintln!("the model file format couldn't be written into the models folder's .crabsim: {error}");
        }
        if let Err(error) = crabsim_catalogue::write_results_tables(catalogue.folder()) {
            eprintln!("the results store's tables couldn't be described in the models folder's .crabsim: {error}");
        }
        if let Err(error) = crabsim_catalogue::write_defaults(catalogue.folder()) {
            eprintln!("crabsim's defaults for agents couldn't be written into the models folder's .crabsim: {error}");
        }
        // The profile's first message, the user's `agents.md` named in it (ADR 0035).
        let first = catalogue.first_message_of(&profile).naming_agents();
        let instructions = match staleness(OutOfDate::now()) {
            Some(warning) => {
                eprintln!("{warning}");
                format!("{warning}\n\n{first}")
            }
            None => first,
        };
        let instructions = if catalogue.folder().is_file() { format!("{instructions}\n\n{IN_FILE}") } else { instructions };
        let instructions = if catalogue.texts_waiting() > 0 { format!("{instructions}\n\n{TEXTS_WAIT}") } else { instructions };
        let longest = with_drafts(&instructions, &catalogue.folder().crabsim_folder().join(crabsim_catalogue::DRAFTS_FOLDER).join("an-agents-name").display().to_string());
        if longest.chars().count() > crabsim_catalogue::INSTRUCTIONS_LIMIT {
            eprintln!(
                "crabsim-mcp's instructions are {} characters, more than the {} a harness such as Claude Code may show its agent: it may cut them short. Shorten the user's own guidance for agents (agent/agents.md).",
                longest.chars().count(),
                crabsim_catalogue::INSTRUCTIONS_LIMIT
            );
        }
        let allowed = tools.iter().map(|tool| tool.name.to_string()).collect();
        Ok(Server { catalogue: Arc::new(catalogue), named: agent.is_some(), name: std::sync::Mutex::new(agent.map(str::to_string)), tools, allowed, instructions })
    }
}

/// The instructions with the agent's drafts folder `folder` after them.
fn with_drafts(instructions: &str, folder: &str) -> String {
    format!("{instructions}\n\nYour drafts folder is {folder}: {DRAFTS}")
}

fn object(schema: &Value) -> JsonObject {
    schema.as_object().cloned().expect("every operation's schema is an object")
}

impl ServerHandler for Server {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new("crabsim", env!("CARGO_PKG_VERSION")))
            .with_instructions(self.instructions())
    }

    /// Learns the agent's name before answering, so the instructions name its drafts folder.
    async fn initialize(&self, request: InitializeRequestParams, context: RequestContext<RoleServer>) -> Result<InitializeResult, ErrorData> {
        self.name_from_harness(&request.client_info.name);
        context.peer.set_peer_info(request.clone());
        self.negotiate_initialize(&request)
    }

    async fn list_tools(&self, _request: Option<PaginatedRequestParams>, _context: RequestContext<RoleServer>) -> Result<ListToolsResult, ErrorData> {
        Ok(ListToolsResult::with_all_items(self.tools.clone()))
    }

    /// Runs the operation on a thread where blocking is fine. A failed operation is a tool
    /// result marked as an error, holding the error as JSON, so the agent reads it. The client
    /// cancelling the call is passed on: rmcp only tells the handler, which would otherwise run a
    /// wait to its end and take as given what the client never receives.
    async fn call_tool(&self, request: CallToolRequestParams, context: RequestContext<RoleServer>) -> Result<CallToolResponse, ErrorData> {
        // The harness's name, from this request's `_meta` where a client sends it there and never
        // sends `initialize` (MCP 2026-07-28, as Claude Code does), or else from `initialize`.
        if let Some(client) = context.client_info() {
            self.name_from_harness(&client.name);
        }
        let name = request.name.to_string();
        if !self.allowed.contains(&name) {
            let refused = crabsim_catalogue::OperationError::new(crabsim_catalogue::ErrorKind::NotAllowed, format!("{name} isn't among the operations this agent's profile gives it"));
            return Ok(CallToolResult::error(vec![ContentBlock::text(refused.to_json().to_string())]).into());
        }
        let catalogue = Arc::clone(&self.catalogue);
        let gives_image = catalogue.operations().any(|operation| operation.name == name && operation.gives_image);
        let input = Value::Object(request.arguments.unwrap_or_default());
        let cancelled = context.ct.clone();
        let outcome = tokio::task::spawn_blocking(move || catalogue.call_cancellable(&name, input, &|| cancelled.is_cancelled()))
            .await
            .map_err(|error| ErrorData::internal_error(format!("the operation stopped: {error}"), None))?;
        Ok(match outcome {
            Ok(output) => answer(output, gives_image),
            Err(error) => CallToolResult::error(vec![ContentBlock::text(error.to_json().to_string())]),
        }
        .into())
    }
}

/// An operation's output as a tool's result. An image comes as one, beside the rest as text and
/// never as structured content: Claude Code passes over a result's images when it has any.
fn answer(mut output: Value, gives_image: bool) -> CallToolResult {
    if !gives_image {
        return CallToolResult::structured(output);
    }
    let image = crabsim_catalogue::take_image(&mut output);
    let mut content = vec![ContentBlock::text(output.to_string())];
    content.extend(image.map(|image| ContentBlock::image(image, "image/png")));
    CallToolResult::success(content)
}

fn main() -> ExitCode {
    // Logging goes to stderr: stdout carries the protocol.
    let _ = env_logger::Builder::from_default_env().target(env_logger::Target::Stderr).try_init();
    let opts = Opts::parse();
    let opened = crabsim_catalogue::project_place(opts.models.as_deref(), opts.file.as_deref()).and_then(|place| {
        let mut settings = Settings::new(place, Source::Mcp);
        settings.edit_timeout = opts.edit_timeout;
        Catalogue::open(settings)
    });
    let catalogue = match opened {
        Ok(catalogue) => catalogue,
        Err(error) => {
            eprintln!("crabsim-mcp can't start: {error}");
            return ExitCode::FAILURE;
        }
    };
    if let Some(looking) = catalogue.looking() {
        eprintln!("{}", looking.notice());
    }
    catalogue.check_libraries_aside();
    let server = match Server::new(catalogue, opts.agent.as_deref(), &opts.profile, opts.operations) {
        Ok(server) => server,
        Err(why) => {
            eprintln!("crabsim-mcp can't start: {why}");
            return ExitCode::FAILURE;
        }
    };
    let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build().expect("a tokio runtime starts");
    let served = runtime.block_on(async {
        let service = server.serve(rmcp::transport::stdio()).await?;
        service.waiting().await?;
        Ok::<(), Box<dyn std::error::Error>>(())
    });
    match served {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("crabsim-mcp stopped: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{staleness, with_drafts};
    use crabsim_catalogue::{first_message, OutOfDate, INSTRUCTIONS_LIMIT};

    /// Claude Code is reported to cut a server's instructions at 2,048 characters, so crabsim's own,
    /// with a long drafts folder and the staleness warning, stay within them (ADR 0035).
    #[test]
    fn crabsims_instructions_stay_within_what_a_harness_shows() {
        let warning = staleness(OutOfDate::of("abc1234", Some("def5678"))).expect("out of date");
        let drafts = r"C:\Users\someone-with-a-long-name\Documents\crabsim-models\.crabsim\drafts\claude-agent-acp";
        let instructions = with_drafts(&format!("{warning}\n\n{}", first_message()), drafts);
        assert!(instructions.chars().count() <= INSTRUCTIONS_LIMIT, "{} characters: {instructions}", instructions.chars().count());
    }

    #[test]
    fn a_server_built_from_another_commit_than_its_source_says_it_is_out_of_date() {
        let warning = staleness(OutOfDate::of("abc1234", Some("def5678"))).expect("out of date");
        assert!(warning.contains("built from commit abc1234") && warning.contains("now at def5678") && warning.contains("cargo build --release -p crabsim-mcp"), "{warning}");
        assert!(staleness(OutOfDate::of("abc1234-dirty", Some("def5678"))).is_some(), "uncommitted changes on an old commit");
    }

    #[test]
    fn a_current_build_or_one_without_its_source_says_nothing() {
        assert_eq!(OutOfDate::of("abc1234", Some("abc1234")), None);
        assert_eq!(OutOfDate::of("abc1234-dirty", Some("abc1234")), None, "built from the commit the source is at");
        assert_eq!(OutOfDate::of("abc1234", None), None, "the source checkout is gone, or git isn't there");
        assert_eq!(OutOfDate::of("unknown", Some("abc1234")), None, "built outside git");
    }
}
