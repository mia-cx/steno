//! The Model Context Protocol, as far as a server with a few tools needs it: one JSON message on a line.
use crate::{Answer, Ask, INSTRUCTIONS, Part, tools};
use serde_json::{Value, json};
use std::io::{self, BufRead, Write};

/// The versions that work the same for a server like this, the newest first. 2025-03-26 is the only one that has more messages
/// on one line.
const VERSIONS: [&str; 3] = ["2025-11-25", "2025-06-18", "2024-11-05"];
const NOT_JSON: i64 = -32700;
const NO_METHOD: i64 = -32601;
const WRONG_FIELDS: i64 = -32602;

/// Answers an agent until it is gone.
pub fn serve(input: impl BufRead, mut output: impl Write, ask: impl Fn(&Ask) -> Answer) -> io::Result<()> {
    for line in input.lines() {
        if let Some(answer) = answer(&line?, &ask) {
            writeln!(output, "{answer}")?;
            output.flush()?;
        }
    }
    Ok(())
}

/// Nothing for a message that only tells something.
fn answer(line: &str, ask: impl Fn(&Ask) -> Answer) -> Option<Value> {
    let failed = |id: &Value, code: i64, message: String| json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } });
    let Ok(message) = serde_json::from_str::<Value>(line) else {
        return Some(failed(&Value::Null, NOT_JSON, "this is no JSON".into()));
    };
    let (id, fields) = (message.get("id")?, &message["params"]);
    let result = match message["method"].as_str()? {
        "initialize" => {
            let theirs = VERSIONS.into_iter().find(|version| fields["protocolVersion"] == **version);
            json!({
                "protocolVersion": theirs.unwrap_or(VERSIONS[0]),
                "capabilities": { "tools": {} },
                "serverInfo": { "name": "steno", "title": "Steno", "version": env!("CARGO_PKG_VERSION") },
                "instructions": INSTRUCTIONS,
            })
        }
        "ping" => json!({}),
        "tools/list" => json!({ "tools": tools() }),
        "tools/call" => {
            let nothing = json!({});
            let arguments = fields.get("arguments").filter(|fields| !fields.is_null()).unwrap_or(&nothing);
            match serde_json::from_value(json!({ "name": fields["name"], "arguments": arguments })) {
                Ok(asked) => {
                    let (parts, is_error) = match ask(&asked) {
                        Ok(parts) => (parts, false),
                        Err(why) => (vec![Part::Text(why)], true),
                    };
                    let part = |part| match part {
                        Part::Text(text) => json!({ "type": "text", "text": text }),
                        Part::Png { png } => json!({ "type": "image", "data": png, "mimeType": "image/png" }),
                    };
                    let parts: Vec<_> = parts.into_iter().map(part).collect();
                    json!({ "content": parts, "isError": is_error })
                }
                Err(error) => return Some(failed(id, WRONG_FIELDS, error.to_string())),
            }
        }
        other => return Some(failed(id, NO_METHOD, format!("there is no {other}"))),
    };
    Some(json!({ "jsonrpc": "2.0", "id": id, "result": result }))
}
