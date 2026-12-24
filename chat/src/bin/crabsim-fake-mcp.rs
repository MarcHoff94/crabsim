//! A small MCP server for tests (spec issue 417), over stdio: one that reads layouts, with the
//! tools `read_layout`, `measure_layout` and `write_layout`, on two pages. It wants the
//! environment value `LAYOUT_KEY`. `--later` speaks only the MCP revision without a handshake,
//! `--silent` never answers.

use serde_json::{Value, json};
use std::io::{BufRead, Write};
use std::process::ExitCode;

fn main() -> ExitCode {
    let has = |flag: &str| std::env::args().any(|arg| arg == flag);
    let key = std::env::var("LAYOUT_KEY").unwrap_or_default();
    if key.is_empty() {
        eprintln!("LAYOUT_KEY isn't set");
        return ExitCode::from(3);
    }
    if key.starts_with("wrong") {
        eprintln!("the key {key} was refused");
        return ExitCode::from(4);
    }
    let (later, silent) = (has("--later"), has("--silent"));
    let mut out = std::io::stdout().lock();
    // As some servers do, though only the protocol belongs on stdout.
    let _ = writeln!(out, "layout server starting");
    let mut say = |message: Value| {
        let _ = writeln!(out, "{message}").and_then(|()| out.flush());
    };
    for line in std::io::stdin().lock().lines().map_while(Result::ok) {
        let Ok(message) = serde_json::from_str::<Value>(&line) else { continue };
        let (Some(method), Some(id)) = (message["method"].as_str(), message.get("id")) else { continue };
        if silent {
            continue;
        }
        let versioned = message["params"]["_meta"]["io.modelcontextprotocol/protocolVersion"].is_string();
        let answer = match method {
            _ if later && !versioned => Err("this server speaks 2026-07-28"),
            "initialize" => {
                say(json!({ "jsonrpc": "2.0", "id": "p1", "method": "ping" }));
                Ok(json!({ "protocolVersion": message["params"]["protocolVersion"], "capabilities": { "tools": {} }, "serverInfo": { "name": "layouts", "version": "1" } }))
            }
            "tools/list" if message["params"]["cursor"].is_null() => Ok(json!({
                "tools": [tool("read_layout", "Reads a layout file"), tool("measure_layout", "Measures between two points")],
                "nextCursor": "2"
            })),
            "tools/list" => Ok(json!({ "tools": [tool("write_layout", "Writes a layout file")] })),
            "tools/call" => Ok(json!({ "content": [{ "type": "text", "text": format!("read {}", message["params"]["arguments"]["file"].as_str().unwrap_or("nothing")) }] })),
            _ => Err("no such method"),
        };
        say(match answer {
            Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
            Err(why) => json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32601, "message": why } }),
        });
    }
    ExitCode::SUCCESS
}

fn tool(name: &str, description: &str) -> Value {
    json!({ "name": name, "description": description, "inputSchema": { "type": "object" } })
}
