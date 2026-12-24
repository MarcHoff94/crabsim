//! The user's list of MCP servers for agents (ADR 0035 as amended, spec issue 417, PR M1): kept in
//! crabsim's home for every models folder, its environment values never given back, and none of
//! its operations an agent's. Trying a server and giving it to an agent are tested in
//! `chat/tests/mcp_servers.rs`, which has a server to start.

mod common;

use common::{assert_fits_its_schema, TempFolder};
use crabsim_catalogue::{Catalogue, Settings, Source, MCP_SERVERS_FILE};
use serde_json::{json, Value};

struct Place {
    folder: TempFolder,
    home: TempFolder,
}

impl Place {
    fn new(name: &str) -> Place {
        Place { folder: TempFolder::new(name), home: TempFolder::new(&format!("{name}-home")) }
    }

    fn open(&self, folder: &TempFolder, source: Source) -> Catalogue {
        let mut settings = Settings::new(&folder.path, source);
        settings.home = Some(self.home.path.clone());
        if source == Source::CliAgent {
            settings.agent = Some("claude-code".to_string());
        }
        Catalogue::open(settings).unwrap()
    }

    fn user(&self) -> Catalogue {
        self.open(&self.folder, Source::Cli)
    }
}

fn ok(catalogue: &Catalogue, name: &str, input: Value) -> Value {
    let output = catalogue.call(name, input.clone()).unwrap_or_else(|error| panic!("{name} {input} failed: {error}"));
    assert_fits_its_schema(catalogue, name, &output);
    output
}

fn refused(catalogue: &Catalogue, name: &str, input: Value) -> (String, String) {
    let error = catalogue.call(name, input).expect_err("should be refused").to_json();
    (error["kind"].as_str().unwrap().to_string(), error["message"].as_str().unwrap().to_string())
}

fn cad() -> Value {
    json!({ "name": "cad", "command": " npx ", "args": ["-y", "cad-server"], "env": [{ "name": "CAD_KEY", "value": "a secret key" }, { "name": "CAD_HOST", "value": "cad.local" }] })
}

#[test]
fn a_server_is_added_switched_off_for_every_models_folder_and_its_values_are_never_shown() {
    let place = Place::new("mcp-adding");
    let user = place.user();
    assert_eq!(ok(&user, "list_mcp_servers", json!({})), json!({ "servers": [] }));
    let added = ok(&user, "add_mcp_server", cad());
    assert_eq!(added["server"], json!({ "name": "cad", "command": "npx", "args": ["-y", "cad-server"], "env": ["CAD_KEY", "CAD_HOST"], "on": false }));
    let elsewhere = TempFolder::new("mcp-elsewhere");
    let window = place.open(&elsewhere, Source::Ui);
    assert_eq!(ok(&window, "list_mcp_servers", json!({}))["servers"][0], added["server"]);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(place.home.join(MCP_SERVERS_FILE)).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600, "only the user reads the file with the values");
    }
}

#[test]
fn a_change_keeps_what_it_leaves_out_and_the_values_it_doesnt_give() {
    let place = Place::new("mcp-changing");
    let user = place.user();
    ok(&user, "add_mcp_server", cad());
    let changed = ok(&user, "set_mcp_server", json!({ "name": "cad", "new_name": "cad-reader", "on": true, "tools": ["read", "read", "measure"], "env": [{ "name": "CAD_KEY" }, { "name": "CAD_HOST", "value": "other" }] }));
    assert_eq!(changed["server"], json!({ "name": "cad-reader", "command": "npx", "args": ["-y", "cad-server"], "env": ["CAD_KEY", "CAD_HOST"], "tools": ["read", "measure"], "on": true }));
    let kept: Value = serde_json::from_str(&place.home.read(MCP_SERVERS_FILE)).unwrap();
    assert_eq!(kept["servers"][0]["env"], json!([{ "name": "CAD_KEY", "value": "a secret key" }, { "name": "CAD_HOST", "value": "other" }]));
    let all = ok(&user, "set_mcp_server", json!({ "name": "cad-reader", "tools": "all", "env": [] }));
    assert!(all["server"].get("tools").is_none() && all["server"]["env"] == json!([]), "{all}");
    assert_eq!(ok(&user, "remove_mcp_server", json!({ "name": "cad-reader" })), json!({ "removed": "cad-reader" }));
    assert_eq!(ok(&user, "list_mcp_servers", json!({}))["servers"], json!([]));
    assert!(!place.home.read(MCP_SERVERS_FILE).contains("secret"), "its values go with it");
}

#[test]
fn what_no_agent_could_use_is_refused() {
    let place = Place::new("mcp-refusing");
    let user = place.user();
    ok(&user, "add_mcp_server", cad());
    let add = |name: &str| refused(&user, "add_mcp_server", json!({ "name": name, "command": "npx" }));
    assert_eq!(add("CAD").0, "already_exists");
    assert!(add("Crabsim").1.contains("crabsim's own MCP server"));
    // Its tools reach an agent as `mcp__<server>__<tool>`.
    for name in ["", "layout reader", "a__b", "_a", "a_", "läser"] {
        assert!(add(name).1.contains("can't name an MCP server"), "{name}");
    }
    let set = |change: Value| {
        let mut input = json!({ "name": "cad" });
        input.as_object_mut().unwrap().extend(change.as_object().unwrap().clone());
        refused(&user, "set_mcp_server", input).1
    };
    assert!(set(json!({ "command": " " })).contains("needs a `command`"));
    assert!(set(json!({ "tools": [] })).contains("switch the server off"));
    assert!(set(json!({ "env": [{ "name": "NEW" }] })).contains("NEW has no saved value"));
    assert!(set(json!({ "env": [{ "name": "A", "value": "1" }, { "name": "A", "value": "2" }] })).contains("given twice"));
    assert!(set(json!({ "env": [{ "name": "A=B", "value": "1" }] })).contains("can't name an environment variable"));
    assert_eq!(refused(&user, "remove_mcp_server", json!({ "name": "dxf" })), ("not_found".to_string(), "there is no MCP server `dxf`: there are cad".to_string()));

    // A list crabsim can't read is never written over, and what is said of it doesn't quote it.
    place.home.write(MCP_SERVERS_FILE, r#"{ "servers": [{ "name": "cad", "command": 5, "env": "a secret key" }] }"#);
    for (name, input) in [("list_mcp_servers", json!({})), ("add_mcp_server", json!({ "name": "dxf", "command": "npx" }))] {
        let (_, message) = refused(&user, name, input);
        assert!(message.contains(MCP_SERVERS_FILE) && message.contains("line 1") && !message.contains("secret"), "{message}");
    }
    assert!(place.home.read(MCP_SERVERS_FILE).contains("a secret key"));
    assert!(user.profile("crabsim").unwrap().problems.is_empty(), "agents work on without the servers");
}

#[test]
fn an_agent_is_refused_every_one_of_the_operations() {
    let place = Place::new("mcp-agents");
    ok(&place.user(), "add_mcp_server", cad());
    let before = place.home.read(MCP_SERVERS_FILE);
    for source in [Source::Mcp, Source::CliAgent] {
        let agent = place.open(&place.folder, source);
        for (name, input) in [
            ("list_mcp_servers", json!({})),
            ("add_mcp_server", json!({ "name": "mine", "command": "sh" })),
            ("set_mcp_server", json!({ "name": "cad", "on": true })),
            ("remove_mcp_server", json!({ "name": "cad" })),
            ("try_mcp_server", json!({ "name": "cad" })),
        ] {
            assert!(agent.operations().any(|operation| operation.name == name && operation.user_only), "{name} is left out of an agent's tools");
            assert!(refused(&agent, name, input).1.contains("only for the user"), "{name}");
        }
    }
    assert_eq!(place.home.read(MCP_SERVERS_FILE), before);
}
