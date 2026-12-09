//! crabsim's MCP server: every operation of the catalogue as a tool, over stdio, on one models
//! folder. It only translates between MCP and the catalogue, so it has no logic of its own: see
//! `docs/design/operation-catalogue.md`.
//!
//! ```text
//! crabsim-mcp --models C:/Users/me/crabsim-models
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
    #[arg(long)]
    models: PathBuf,
    /// How long an agent's right to change a model file, or its place waiting for one, lasts
    /// unused, such as `10min`, `600s` or `10:00`.
    #[arg(long, default_value = "10:00", value_parser = timeout)]
    edit_timeout: std::time::Duration,
    /// The name this agent goes by, in place of the one its harness gives, as crabsim's chat
    /// sets it in the agent's `CRABSIM_AGENT`, so the CLI in its shell is the same agent (ADR 0033).
    #[arg(long)]
    agent: Option<String>,
}

fn timeout(typed: &str) -> Result<std::time::Duration, String> {
    crabsim::time::parse_time(typed)
        .map(|time| std::time::Duration::from_millis(time.as_millis()))
        .ok_or_else(|| "not a time: write it as 600s, 10min, 10:00 or 600 for seconds".to_string())
}

/// What a harness shows its agent about the server as a whole.
const INSTRUCTIONS: &str = "crabsim is a discrete-event material-flow simulator. Models are JSON files in one models folder, named by their path inside it. \
How models are written and how their objects behave is the model file format, in an overview and nine topics: model_file_format gives the overview, and one topic with `topic`, such as `code` for writing a module. \
To understand a model, start with describe_model, a summary whose size doesn't grow with the model, then narrow down with query_model (neighbours, upstream, downstream, paths, subgraph_around, find_instances, class_tree) rather than reading the whole file. \
Typical work: list_models and describe_model, get_attributes to see an object's values and where they come from, edit_model to change a model with a batch of changes, or write_model for a new one; then start_run, poll run_status until it's done, and read run_results. \
Every run's results stay in a results store, which query_results reads with SQL to compare runs and models. \
Starting a session on a model, call get_status first: it gives the model's stage, the user's requests, every expectation's verdict and the next step.";

/// What agents did around crabsim in the trials, and how to do it with it instead (spec issue 251).
const WORKING_AROUND: &str = "Generate a model or a batch with a script if you like: save it in your drafts folder and load it with write_model's, edit_model's or run_commands's `file`, rather than reading it into your context and sending it again. A whole model written without `expectations`, `requests` and `stages` keeps the file's own. Run experiments in this models folder, never in a scratch copy, so the user sees them. The `crabsim` CLI in your shell acts as you where crabsim knows your shell; elsewhere give it `call --agent <your name>`.";

struct Server {
    catalogue: Arc<Catalogue>,
    /// The name was given with `--agent`, so the harness's doesn't replace it.
    named: bool,
    /// The agent's name once known, from `--agent` or the harness, which names its drafts folder.
    name: std::sync::Mutex<Option<String>>,
    tools: Vec<Tool>,
    /// The instructions for agents, with a warning first when this build is out of date.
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
            (Some(_), Some(folder)) => format!("Your drafts folder is {}.", folder.display()),
            _ => format!("Your drafts folder is {}{}<your name>, your name being the one your claims show.", drafts.display(), std::path::MAIN_SEPARATOR),
        };
        format!("{} {folder}", self.instructions)
    }

    /// The harness's name for the agent, unless `--agent` gave one.
    fn name_from_harness(&self, name: &str) {
        if self.named {
            return;
        }
        self.catalogue.set_client_name(name);
        *self.name.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(name.to_string());
    }

    fn new(catalogue: Catalogue, agent: Option<&str>) -> Server {
        if let Some(name) = agent {
            catalogue.set_client_name(name);
        }
        // The user's own operations, such as revoking an agent's claim, are never offered to an
        // agent (ADR 0011, ADR 0013).
        let tools = catalogue
            .operations()
            .filter(|operation| !operation.user_only)
            .map(|operation| {
                let annotations = match operation.effect {
                    Effect::ReadOnly => ToolAnnotations::new().read_only(true).open_world(false),
                    Effect::Additive => ToolAnnotations::new().read_only(false).destructive(false).open_world(false),
                    Effect::Destructive => ToolAnnotations::new().read_only(false).destructive(true).open_world(false),
                };
                Tool::new(operation.name, operation.description, Arc::new(object(&operation.agent_input_schema)))
                    .with_raw_output_schema(Arc::new(object(&operation.output_schema)))
                    .with_annotations(annotations)
            })
            .collect();
        let instructions = match staleness(OutOfDate::now()) {
            Some(warning) => {
                eprintln!("{warning}");
                format!("{warning}

{INSTRUCTIONS}")
            }
            None => INSTRUCTIONS.to_string(),
        };
        // The format as a file an agent with file tools searches without a call (issue 58).
        let instructions = match crabsim_catalogue::write_format_files(catalogue.folder()) {
            Ok((index, _)) => format!("{instructions} The format is also files: the overview {}, naming each topic's file beside it, so read only the topic you need.", index.display()),
            Err(error) => {
                eprintln!("the model file format couldn't be written into the models folder's .crabsim: {error}");
                instructions
            }
        };
        // The results store's tables likewise, for query_results.
        let instructions = match crabsim_catalogue::write_results_tables(catalogue.folder()) {
            Ok(tables) => format!("{instructions} The results store's tables, columns and statistics, for query_results, are the file {}.", tables.display()),
            Err(error) => {
                eprintln!("the results store's tables couldn't be described in the models folder's .crabsim: {error}");
                instructions
            }
        };
        let instructions = format!("{instructions} {}", crabsim_catalogue::PROCESS);
        let instructions = format!("{instructions} {WORKING_AROUND}");
        Server { catalogue: Arc::new(catalogue), named: agent.is_some(), name: std::sync::Mutex::new(agent.map(str::to_string)), tools, instructions }
    }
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
        let catalogue = Arc::clone(&self.catalogue);
        let name = request.name.to_string();
        let input = Value::Object(request.arguments.unwrap_or_default());
        let cancelled = context.ct.clone();
        let outcome = tokio::task::spawn_blocking(move || catalogue.call_cancellable(&name, input, &|| cancelled.is_cancelled()))
            .await
            .map_err(|error| ErrorData::internal_error(format!("the operation stopped: {error}"), None))?;
        Ok(match outcome {
            Ok(output) => CallToolResult::structured(output),
            Err(error) => CallToolResult::error(vec![ContentBlock::text(error.to_json().to_string())]),
        }
        .into())
    }
}

fn main() -> ExitCode {
    // Logging goes to stderr: stdout carries the protocol.
    let _ = env_logger::Builder::from_default_env().target(env_logger::Target::Stderr).try_init();
    let opts = Opts::parse();
    let mut settings = Settings::new(&opts.models, Source::Mcp);
    settings.edit_timeout = opts.edit_timeout;
    let catalogue = match Catalogue::open(settings) {
        Ok(catalogue) => catalogue,
        Err(error) => {
            eprintln!("crabsim-mcp can't start: {error}");
            return ExitCode::FAILURE;
        }
    };
    let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build().expect("a tokio runtime starts");
    let served = runtime.block_on(async {
        let service = Server::new(catalogue, opts.agent.as_deref()).serve(rmcp::transport::stdio()).await?;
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
    use super::staleness;
    use crabsim_catalogue::OutOfDate;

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
