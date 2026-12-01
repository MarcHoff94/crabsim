//! The ACP registry as the chat's picker reads it (spec issue 174, PR 3): which agents it lists,
//! Claude first, and how each would be installed on a platform, from a copy of eight of the 46
//! agents it listed on 2026-11-30.

use crabsim_chat::registry::{Archive, Registry, Route};

fn registry() -> Registry {
    Registry::read(include_str!("registry/registry.json")).expect("the registry is read")
}

#[test]
fn claude_comes_first_as_the_suggested_agent_and_the_rest_by_name() {
    let registry = registry();
    let names: Vec<&str> = registry.in_order().iter().map(|listed| listed.name.as_str()).collect();
    assert_eq!(names, ["Claude Agent", "Amp", "Codex", "Cursor", "fast-agent", "goose", "Kilo", "Muse Code"]);
    assert!(registry.in_order()[0].suggested());
    assert!(!registry.in_order()[1].suggested());
}

#[test]
fn an_agent_is_read_with_what_the_picker_shows_of_it() {
    let registry = registry();
    let claude = registry.get("claude-acp").expect("Claude is listed");
    assert_eq!(claude.name, "Claude Agent");
    assert_eq!(claude.version, "0.113.0");
    assert_eq!(claude.description, "ACP wrapper for Anthropic's Claude");
    assert_eq!(claude.license, "proprietary");
    assert_eq!(claude.license_url.as_deref(), Some("https://github.com/agentclientprotocol/claude-agent-acp/blob/main/LICENSE"));
    // Without a website, its repository is where to read about it.
    assert_eq!(claude.website.as_deref(), Some("https://github.com/agentclientprotocol/claude-agent-acp"));
    assert_eq!(claude.authors, ["Anthropic", "Zed Industries", "JetBrains"]);
}

#[test]
fn claude_on_windows_installs_through_npm_since_it_has_no_download_there() {
    let Ok(Route::Npm(npm)) = registry().get("claude-acp").unwrap().route(Some("windows-x86_64")) else { panic!("Claude goes through npm on Windows") };
    assert_eq!(npm.package, "@agentclientprotocol/claude-agent-acp");
    assert_eq!(npm.version, "0.113.0");
    assert!(npm.args.is_empty());
}

#[test]
fn a_download_checked_by_its_checksum_comes_before_npm() {
    let registry = registry();
    let Ok(Route::Download(download)) = registry.get("claude-acp").unwrap().route(Some("linux-x86_64")) else { panic!("Claude is a download on Linux") };
    assert_eq!(download.url, "https://github.com/agentclientprotocol/claude-agent-acp/releases/download/v0.113.0/claude-agent-acp-linux-x64.tar.gz");
    assert_eq!(download.sha256, "493595c4caef6dfb5d20f187ae96f887188262a281b0db95bb794d1977ddaf02");
    assert_eq!(download.archive, Archive::TarGz);
    assert_eq!(download.program, ["claude-agent-acp"]);
    let Ok(Route::Download(kilo)) = registry.get("kilo").unwrap().route(Some("windows-x86_64")) else { panic!("Kilo is a download on Windows") };
    assert_eq!(kilo.archive, Archive::Zip);
    assert_eq!(kilo.program, ["kilo.exe"]);
    assert_eq!(kilo.args, ["acp"]);
}

#[test]
fn a_download_without_a_checksum_is_refused_as_the_owner_chose() {
    let refused = registry().get("cursor").unwrap().route(Some("windows-x86_64")).unwrap_err();
    assert!(refused.contains("checksum"), "{refused}");
}

#[test]
fn an_agent_through_uv_is_refused() {
    let refused = registry().get("fast-agent").unwrap().route(Some("windows-x86_64")).unwrap_err();
    assert!(refused.contains("uv"), "{refused}");
}

#[test]
fn an_agent_with_nothing_for_the_platform_says_so() {
    let refused = registry().get("amp-acp").unwrap().route(Some("freebsd-x86_64")).unwrap_err();
    assert!(refused.contains("no download for freebsd-x86_64"), "{refused}");
    let refused = registry().get("amp-acp").unwrap().route(None).unwrap_err();
    assert!(refused.contains("this platform"), "{refused}");
}

#[test]
fn npm_is_offered_only_where_crabsim_has_a_node_runtime_to_fetch() {
    // Node.js gives no build for musl, so Codex, which comes only through npm, can't be installed there.
    let refused = registry().get("codex-acp").unwrap().route(Some("linux-x86_64-musl")).unwrap_err();
    assert!(refused.contains("Node.js"), "{refused}");
    assert!(matches!(registry().get("codex-acp").unwrap().route(Some("darwin-aarch64")), Ok(Route::Npm(_))));
}

#[test]
fn an_archive_is_told_by_how_its_address_ends_and_a_bare_program_is_one_too() {
    let registry = registry();
    let Ok(Route::Download(goose)) = registry.get("goose").unwrap().route(Some("linux-x86_64")) else { panic!() };
    assert_eq!(goose.archive, Archive::TarBz2);
    let Ok(Route::Download(goose)) = registry.get("goose").unwrap().route(Some("windows-x86_64")) else { panic!() };
    // A command's path is read with either slash, as the registry writes them.
    assert_eq!(goose.program, ["goose-package", "goose.exe"]);
    let Ok(Route::Download(muse)) = registry.get("muse-code").unwrap().route(Some("windows-x86_64")) else { panic!() };
    assert_eq!(muse.archive, Archive::Program);
    assert_eq!(muse.program, ["muse.exe"]);
    assert_eq!(muse.env, [("MUSE_EXPERIMENTAL_ACP".to_string(), "on".to_string())]);
}

#[test]
fn a_registry_that_cant_be_read_says_why_and_an_entry_missing_its_name_is_left_out() {
    assert!(Registry::read("not a registry").is_err());
    assert!(Registry::read(r#"{"version":"1.0.0"}"#).is_err());
    let registry = Registry::read(r#"{"version":"1.0.0","agents":[{"id":"nameless","version":"1"},{"id":"named","name":"Named","version":"2","distribution":{}}]}"#).unwrap();
    assert_eq!(registry.agents.len(), 1);
    assert_eq!(registry.agents[0].id, "named");
}

#[test]
fn an_npm_package_without_a_version_to_pin_is_refused() {
    let registry = Registry::read(r#"{"version":"1.0.0","agents":[{"id":"loose","name":"Loose","version":"1","distribution":{"npx":{"package":"loose-agent"}}}]}"#).unwrap();
    let refused = registry.get("loose").unwrap().route(Some("windows-x86_64")).unwrap_err();
    assert!(refused.contains("version"), "{refused}");
}

#[cfg(all(windows, target_arch = "x86_64"))]
#[test]
fn this_platform_is_named_as_the_registry_names_it() {
    assert_eq!(crabsim_chat::registry::platform(), Some("windows-x86_64"));
}
