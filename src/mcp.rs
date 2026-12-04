//! `loopview --mcp`: a stdio MCP server (JSON-RPC 2.0, one message per line). Four read-only tools over the session
//! model. Their output is the `--json` session schema (see plain.rs), not a second format.
//! Logs never go to stdout: stdout carries protocol lines only.
use std::collections::BTreeMap;
use std::io::{BufRead, Write};

use serde_json::{json, Value};

use crate::claude::Session;
use crate::plain::{session_json, SCHEMA_VERSION};

/// Protocol versions this server speaks, newest first. An initialize request for one of these gets it back.
const VERSIONS: [&str; 3] = ["2025-06-18", "2025-03-26", "2024-11-05"];
const DEFAULT_HOURS: f64 = 2.0;

const PARSE_ERROR: i64 = -32700;
const INVALID_REQUEST: i64 = -32600;
const METHOD_NOT_FOUND: i64 = -32601;
const INVALID_PARAMS: i64 = -32602;

/// Reads requests from `input` and writes replies to `output` until input ends. `load` reads the sessions on each
/// tools/call (no cache). `now` gives epoch seconds for the time-window tools.
pub fn serve<R: BufRead, W: Write>(
    input: R,
    mut output: W,
    mut load: impl FnMut() -> Vec<Session>,
    now: impl Fn() -> i64,
) -> std::io::Result<()> {
    for line in input.lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        if let Some(reply) = handle_line(&line, &mut load, &now) {
            writeln!(output, "{reply}")?;
            output.flush()?;
        }
    }
    Ok(())
}

/// One reply for one input line. None for a notification (no id), which gets no reply.
fn handle_line(line: &str, load: &mut impl FnMut() -> Vec<Session>, now: &impl Fn() -> i64) -> Option<Value> {
    let msg: Value = match serde_json::from_str(line) {
        Ok(v) => v,
        Err(_) => return Some(error_reply(Value::Null, PARSE_ERROR, "Parse error")),
    };
    let Some(obj) = msg.as_object() else {
        // A batch array is not in protocol 2025-06-18; a bare value is not a request.
        return Some(error_reply(Value::Null, INVALID_REQUEST, "Invalid Request"));
    };
    let id = obj.get("id").cloned();
    let Some(method) = obj.get("method").and_then(Value::as_str) else {
        // A reply from the client or a malformed request. Nothing to answer unless it has an id.
        return id.map(|id| error_reply(id, INVALID_REQUEST, "Invalid Request"));
    };
    let params = obj.get("params").cloned().unwrap_or(Value::Null);
    let id = id?; // notifications have no id and no reply
    let result = match method {
        "initialize" => Ok(initialize(&params)),
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({"tools": tools()})),
        "tools/call" => tools_call(&params, load, now),
        _ => return Some(error_reply(id, METHOD_NOT_FOUND, "Method not found")),
    };
    Some(match result {
        Ok(result) => json!({"jsonrpc": "2.0", "id": id, "result": result}),
        Err((code, message)) => error_reply(id, code, &message),
    })
}

fn error_reply(id: Value, code: i64, message: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
}

fn initialize(params: &Value) -> Value {
    let asked = params.get("protocolVersion").and_then(Value::as_str);
    let version = asked.filter(|v| VERSIONS.contains(v)).unwrap_or(VERSIONS[0]);
    json!({
        "protocolVersion": version,
        "capabilities": {"tools": {}},
        "serverInfo": {"name": "loopview", "version": env!("CARGO_PKG_VERSION")},
    })
}

fn tools() -> Value {
    json!([
        {
            "name": "list_sessions",
            "description": "List agent sessions (Claude Code, Codex) with health, tool calls and errors. Same fields as `loopview --json`, without requests.",
            "inputSchema": {
                "type": "object",
                "properties": {"source": {"type": "string", "enum": ["claude_code", "codex"], "description": "Only this agent's sessions."}},
                "additionalProperties": false
            }
        },
        {
            "name": "get_session",
            "description": "One or more sessions whose id starts with `id`, with their requests (tool names only, never prompt text).",
            "inputSchema": {
                "type": "object",
                "properties": {"id": {"type": "string", "minLength": 1, "description": "Session id prefix."}},
                "required": ["id"],
                "additionalProperties": false
            }
        },
        {
            "name": "health",
            "description": "Count of sessions per health state, and the ids of looping and stalled sessions.",
            "inputSchema": {"type": "object", "properties": {}, "additionalProperties": false}
        },
        {
            "name": "recent_errors",
            "description": "Sessions with at least one tool error and a record in the last `hours` hours.",
            "inputSchema": {
                "type": "object",
                "properties": {"hours": {"type": "number", "exclusiveMinimum": 0, "default": DEFAULT_HOURS, "description": "Look-back window in hours."}},
                "additionalProperties": false
            }
        }
    ])
}

/// Dispatches tools/call. Unknown tool name is a protocol error (-32602). A bad argument or a failed lookup is a
/// tool result with `isError: true`.
fn tools_call(
    params: &Value,
    load: &mut impl FnMut() -> Vec<Session>,
    now: &impl Fn() -> i64,
) -> Result<Value, (i64, String)> {
    let name = params
        .get("name")
        .and_then(Value::as_str)
        .ok_or((INVALID_PARAMS, "tools/call needs a tool name".to_string()))?;
    let empty = json!({});
    let args = params.get("arguments").unwrap_or(&empty);
    let outcome = match name {
        "list_sessions" => list_sessions(args, &load()),
        "get_session" => get_session(args, &load()),
        "health" => Ok(health(&load())),
        "recent_errors" => recent_errors(args, &load(), now()),
        _ => return Err((INVALID_PARAMS, format!("Unknown tool: {name}"))),
    };
    Ok(match outcome {
        Ok(value) => tool_result(&value, false),
        Err(message) => tool_result(&json!(message), true),
    })
}

/// The MCP tool result: one text item holding the JSON. `text` is a string, so the client parses it.
fn tool_result(value: &Value, is_error: bool) -> Value {
    let text = match value {
        Value::String(s) if is_error => s.clone(),
        _ => value.to_string(),
    };
    json!({"content": [{"type": "text", "text": text}], "isError": is_error})
}

fn list_sessions(args: &Value, sessions: &[Session]) -> Result<Value, String> {
    let source = match args.get("source") {
        None | Some(Value::Null) => None,
        Some(v) => match v.as_str() {
            Some(s @ ("claude_code" | "codex")) => Some(s),
            _ => return Err("source must be \"claude_code\" or \"codex\"".to_string()),
        },
    };
    let rows: Vec<Value> = sessions
        .iter()
        .map(|s| session_json(s, None))
        .filter(|v| source.is_none_or(|want| v["source"] == want))
        .collect();
    Ok(json!({"schema_version": SCHEMA_VERSION, "sessions": rows}))
}

fn get_session(args: &Value, sessions: &[Session]) -> Result<Value, String> {
    let prefix = args.get("id").and_then(Value::as_str).ok_or("get_session needs an id string")?;
    // An empty prefix would match every session and dump every request: same rule as --session.
    if prefix.is_empty() {
        return Err("id must not be empty".to_string());
    }
    let rows: Vec<Value> =
        sessions.iter().filter(|s| s.id.starts_with(prefix)).map(|s| session_json(s, Some(&s.requests))).collect();
    if rows.is_empty() {
        return Err(format!("No session id starts with {prefix}"));
    }
    Ok(json!({"schema_version": SCHEMA_VERSION, "sessions": rows}))
}

fn health(sessions: &[Session]) -> Value {
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for s in sessions {
        *counts.entry(s.health.unwrap_or("none")).or_default() += 1;
    }
    let ids = |state: &str| -> Vec<&str> {
        sessions.iter().filter(|s| s.health == Some(state)).map(|s| s.id.as_str()).collect()
    };
    json!({
        "schema_version": SCHEMA_VERSION,
        "counts": counts,
        "looping": ids("looping"),
        "stalled": ids("stalled"),
    })
}

fn recent_errors(args: &Value, sessions: &[Session], now: i64) -> Result<Value, String> {
    let hours = match args.get("hours") {
        None | Some(Value::Null) => DEFAULT_HOURS,
        Some(v) => v.as_f64().filter(|h| *h > 0.0).ok_or("hours must be a number above 0")?,
    };
    let window = (hours * 3600.0) as i64;
    let since = now - window.min(i64::MAX / 2);
    let rows: Vec<Value> = sessions
        .iter()
        .filter(|s| s.tool_errors > 0 && s.last_record.is_some_and(|t| t >= since))
        .map(|s| session_json(s, None))
        .collect();
    Ok(json!({"schema_version": SCHEMA_VERSION, "hours": hours, "window_s": window, "sessions": rows}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_is_echoed_only_when_supported() {
        assert_eq!(initialize(&json!({"protocolVersion": "2024-11-05"}))["protocolVersion"], "2024-11-05");
        assert_eq!(initialize(&json!({"protocolVersion": "1999-01-01"}))["protocolVersion"], VERSIONS[0]);
        assert_eq!(initialize(&json!({}))["protocolVersion"], VERSIONS[0]);
    }
}
