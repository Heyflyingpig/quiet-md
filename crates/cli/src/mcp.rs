//! `quiet mcp`: the CLI as an MCP server (JSON-RPC 2.0, one message per
//! line on stdin/stdout) for agents with no shell. Two tools only, so the
//! schemas cost little context: `quiet` runs a command line, `quiet_run` a
//! script. Each call opens the library afresh, as a command would. With
//! `--app`, Quiet itself in the agent's side panel too (`panel`).

use std::io::{BufRead, Write};

use serde_json::{Value, json};

use crate::panel::Panel;
use crate::{Input, execute};

const INSTRUCTIONS: &str = "Quiet is a notes library of documents, boards and databases. Read the guide first: call `quiet` with args [\"skill\"]. Use `quiet` for one step (outline, read a section, insert…) and `quiet_run` for anything with a loop or several steps.";

fn tools() -> Value {
    json!([
        {
            "name": "quiet",
            "description": "Run one `quiet` command on the Quiet library and get its output, e.g. [\"outline\", \"周报\"], [\"find\", \"budget\"], [\"insert\", \"周报\", \"--after\", \"#3~k7f2\", \"--md\", \"- [ ] item\"]. [\"help\"] lists commands; [\"skill\"] prints the full guide. An option value of \"-\" reads `stdin`.",
            "inputSchema": { "type": "object", "properties": {
                "args": { "type": "array", "items": { "type": "string" }, "description": "The command line after `quiet`, one argument per item" },
                "stdin": { "type": "string", "description": "Text for an option given as -, e.g. --md -" }
            }, "required": ["args"] }
        },
        {
            "name": "quiet_run",
            "description": "Run a JavaScript script against the library's `lib` API (see the guide's Script API) as one transaction: nothing is written if it throws. Return or print a small result.",
            "inputSchema": { "type": "object", "properties": {
                "code": { "type": "string" },
                "dry_run": { "type": "boolean", "description": "Show what would change, write nothing" },
                "timeout": { "type": "number", "description": "Seconds, default 60" }
            }, "required": ["code"] }
        }
    ])
}

/// A tool call as a command line; its output and whether it failed.
fn call(name: &str, args: &Value, library: &[String]) -> (String, bool) {
    let mut raw: Vec<String> = library.to_vec();
    let mut input = None;
    match name {
        "quiet" => {
            let Some(list) = args.get("args").and_then(Value::as_array) else { return ("args: a list of strings".into(), true) };
            raw.extend(list.iter().map(|v| v.as_str().map_or_else(|| v.to_string(), str::to_string)));
            input = args.get("stdin").and_then(Value::as_str).map(str::to_string);
            if raw.get(library.len()).is_some_and(|c| c == "mcp") { return ("already serving".into(), true); }
        }
        "quiet_run" => {
            let Some(code) = args.get("code").and_then(Value::as_str) else { return ("code: the script".into(), true) };
            raw.extend(["run".to_string(), "-e".to_string(), code.to_string()]);
            if args.get("dry_run").and_then(Value::as_bool) == Some(true) { raw.push("--dry-run".into()); }
            if let Some(t) = args.get("timeout").and_then(Value::as_u64) { raw.extend(["--timeout".to_string(), t.to_string()]); }
        }
        _ => return (format!("no tool {name:?}"), true),
    }
    let name = crate::usage::name(&raw);
    let mut out = String::new();
    let r = execute(raw, Input(Some(input.unwrap_or_default())), &mut out);
    crate::usage::count(&name, r.is_ok());
    match r {
        Ok(()) => (out, false),
        Err(e) => { if !out.is_empty() && !out.ends_with('\n') { out.push('\n'); } out += &e.text(); (out, true) }
    }
}

fn answer(id: &Value, result: Value) -> Value { json!({ "jsonrpc": "2.0", "id": id, "result": result }) }

fn error(id: &Value, code: i64, message: &str) -> Value { json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } }) }

/// One message in, the reply (None for a notification).
fn handle(msg: &Value, library: &[String], panel: Option<&Panel>) -> Option<Value> {
    let id = msg.get("id")?.clone();
    let method = msg.get("method").and_then(Value::as_str).unwrap_or("");
    let params = msg.get("params").cloned().unwrap_or(json!({}));
    Some(match method {
        "initialize" => {
            // The client is who writes: a page open in Quiet whose save merges its change names it.
            let client = params.pointer("/clientInfo/name").and_then(Value::as_str).unwrap_or("");
            let mut actor = fdl_core::provenance::Actor::cli(fdl_core::provenance::ActorKind::Mcp);
            if actor.name.is_empty() { actor.name = pretty_client(client); }
            fdl_core::provenance::set_actor(actor);
            let version = params.get("protocolVersion").and_then(Value::as_str).unwrap_or("2025-06-18");
            let mut caps = json!({ "tools": {} });
            // The composer's @-mentions search the library (openai/mcp-extensions: `extensions`, older hosts `experimental`).
            if panel.is_some() { let m = json!({ "openai/mentions": { "searchTool": "search_notes" } }); caps["resources"] = json!({}); caps["extensions"] = m.clone(); caps["experimental"] = m; }
            answer(&id, json!({ "protocolVersion": version, "capabilities": caps, "serverInfo": { "name": "quiet", "title": "Quiet", "version": env!("CARGO_PKG_VERSION") }, "instructions": INSTRUCTIONS }))
        }
        "ping" => answer(&id, json!({})),
        "tools/list" => { let mut t = tools(); if let (Some(p), Some(a)) = (panel, t.as_array_mut()) { a.extend(p.tools()); } answer(&id, json!({ "tools": t })) }
        "tools/call" => {
            let name = params.get("name").and_then(Value::as_str).unwrap_or("");
            if let Some(r) = panel.and_then(|p| p.call(name, params.get("arguments").unwrap_or(&json!({})))) { return Some(answer(&id, r)); }
            let (text, failed) = call(name, params.get("arguments").unwrap_or(&json!({})), library);
            answer(&id, json!({ "content": [{ "type": "text", "text": text }], "isError": failed }))
        }
        "resources/list" => answer(&id, json!({ "resources": panel.map_or(json!([]), Panel::resources) })),
        "resources/templates/list" => answer(&id, json!({ "resourceTemplates": panel.map_or(json!([]), Panel::templates) })),
        "resources/read" => match panel.map(|p| p.read(params.get("uri").and_then(Value::as_str).unwrap_or(""))) {
            Some(Ok(v)) => answer(&id, v),
            Some(Err(e)) => error(&id, -32002, &e),
            None => error(&id, -32002, "no resources without --app"),
        },
        "prompts/list" => answer(&id, json!({ "prompts": [] })),
        _ => error(&id, -32601, &format!("method not found: {method}")),
    })
}

pub fn serve(args: Vec<String>) -> i32 {
    // `--library DIR` applies to every call.
    let library: Vec<String> = ["--library"].iter().flat_map(|k| match args.iter().position(|a| a == k) { Some(i) if i + 1 < args.len() => vec![k.to_string(), args[i + 1].clone()], _ => vec![] }).collect();
    // `--fetch-web`: the panel's web build fetched now (an install, or the app, getting it ready), then done.
    if args.iter().any(|a| a == "--fetch-web") {
        let shown = std::sync::Mutex::new(String::new());
        let tick = |s: &Value| {
            let (got, total) = (s["got"].as_u64().unwrap_or(0), s["total"].as_u64().unwrap_or(0));
            let line = if total > 0 { format!("{:.1} / {:.1} MB", got as f64 / 1e6, total as f64 / 1e6) } else { format!("{:.1} MB", got as f64 / 1e6) };
            let mut last = shown.lock().unwrap_or_else(|e| e.into_inner());
            if *last != line { eprintln!("quiet: fetching the panel's web build: {line}"); *last = line; }
        };
        return match crate::panel::fetch_web(&tick) { Ok(d) => { println!("{}", d.display()); 0 } Err(e) => { eprintln!("quiet: the panel's web build: {e}"); 1 } };
    }
    // `--app`: the panel's HTTP server, for as long as the client keeps stdin open.
    let panel = if args.iter().any(|a| a == "--app") {
        match crate::panel::start(&args, &library) { Ok(p) => Some(p), Err(e) => { eprintln!("quiet mcp --app: {e}"); return 1; } }
    } else { None };
    let panel = panel.as_deref();
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() { continue; }
        let reply = match serde_json::from_str::<Value>(&line) {
            Ok(Value::Array(batch)) => { let r: Vec<Value> = batch.iter().filter_map(|m| handle(m, &library, panel)).collect(); (!r.is_empty()).then(|| json!(r)) }
            Ok(msg) => handle(&msg, &library, panel),
            Err(e) => Some(error(&Value::Null, -32700, &format!("parse error: {e}"))),
        };
        if let Some(r) = reply && writeln!(stdout, "{r}").and_then(|_| stdout.flush()).is_err() { break; }
    }
    0
}

/// An MCP client's `clientInfo.name` as a person would say it.
fn pretty_client(name: &str) -> String {
    match name.to_lowercase().as_str() {
        n if n.contains("claude-code") || n == "claude code" => "Claude Code".into(),
        n if n.contains("claude") => "Claude".into(),
        n if n.contains("codex") => "Codex".into(),
        n if n.contains("cursor") => "Cursor".into(),
        n if n.contains("gemini") => "Gemini CLI".into(),
        n if n.contains("windsurf") => "Windsurf".into(),
        n if n.contains("zed") => "Zed".into(),
        _ => name.to_string(),
    }
}
