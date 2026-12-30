//! Keeping a conversation inside the context of the model that answers. Models differ widely in how
//! much they can read, and the user can switch to a smaller one in the middle of a session.

use serde_json::{json, Value};

/// Rough size of a picture, compared with text.
const IMAGE_CHARS: usize = 4_000;
/// Older tool outputs, and the texts in older tool calls, longer than this are cut.
const LONG_CHARS: usize = 400;
const HEAD_CHARS: usize = 300;
const LEFT_OUT: &str = "\n\n(The earlier part of this conversation is left out: it does not fit in your context. \
If you need something from it, look at the files or ask the user.)";

/// Size of a message as the model reads it, tool calls included: a file that the agent wrote is
/// in the arguments of the call, not in the content.
fn message_chars(m: &Value) -> usize {
    let content = match &m["content"] {
        Value::String(s) => s.len(),
        Value::Array(parts) => parts.iter().map(|p| p["text"].as_str().map_or(IMAGE_CHARS, str::len)).sum(),
        _ => 0,
    };
    let calls = m["tool_calls"].as_array().into_iter().flatten();
    content + calls.map(|c| c["function"]["arguments"].as_str().map_or(0, str::len)).sum::<usize>()
}

pub fn total_chars(messages: &[Value]) -> usize {
    messages.iter().map(message_chars).sum()
}

fn shortened(s: &str, what: &str) -> Option<String> {
    (s.len() > LONG_CHARS).then(|| {
        let head: String = s.chars().take(HEAD_CHARS).collect();
        format!("{head}\n… [older {what} omitted]")
    })
}

fn shorten_texts(v: &mut Value) {
    match v {
        Value::String(s) => {
            if let Some(short) = shortened(s, "text") {
                *s = short;
            }
        }
        Value::Array(l) => l.iter_mut().for_each(shorten_texts),
        Value::Object(o) => o.values_mut().for_each(shorten_texts),
        _ => {}
    }
}

fn shorten_older(messages: &mut [Value], keep_recent: usize) {
    let cutoff = messages.len().saturating_sub(keep_recent);
    for m in &mut messages[..cutoff] {
        if m["role"] == "tool" {
            if let Some(short) = m["content"].as_str().and_then(|s| shortened(s, "tool output")) {
                m["content"] = Value::String(short);
            }
        }
        for call in m.get_mut("tool_calls").and_then(Value::as_array_mut).into_iter().flatten() {
            let Some(text) = call["function"]["arguments"].as_str().filter(|a| a.len() > LONG_CHARS) else {
                continue;
            };
            // Still valid JSON afterwards: servers parse the arguments again.
            let mut args = serde_json::from_str(text).unwrap_or_else(|_| json!({}));
            shorten_texts(&mut args);
            call["function"]["arguments"] = Value::String(args.to_string());
        }
    }
}

/// Shrink older tool outputs and tool calls when the transcript gets large (keeps the last
/// `keep_recent` messages).
pub fn compact_messages(messages: &mut [Value], max_chars: usize, keep_recent: usize) {
    if total_chars(messages) > max_chars {
        shorten_older(messages, keep_recent);
    }
}

/// Bring a request (system message first) down to `max_chars`: shorten what is old, then leave out
/// the oldest turns, then the oldest steps of the current one. The latest user message stays whole,
/// so the result can still be too large.
pub fn fit(messages: &mut Vec<Value>, max_chars: usize) {
    for keep_recent in [16, 6] {
        compact_messages(messages, max_chars, keep_recent);
    }
    let mut dropped = false;
    while total_chars(messages) > max_chars {
        let Some(last_user) = messages.iter().rposition(|m| m["role"] == "user") else { break };
        let range = if last_user > 1 {
            // A whole turn, so that what is left starts with the user again.
            let next = (2..last_user).find(|i| messages[*i]["role"] == "user").unwrap_or(last_user);
            1..next
        } else {
            // One step: the model's message with the results of its calls.
            let first = last_user + 1;
            let end = (first + 1..messages.len()).find(|i| messages[*i]["role"] != "tool").unwrap_or(messages.len());
            if end >= messages.len() {
                break;
            }
            first..end
        };
        messages.drain(range);
        dropped = true;
    }
    if dropped {
        if let Some(system) = messages[0]["content"].as_str() {
            messages[0]["content"] = Value::String(format!("{system}{LEFT_OUT}"));
        }
    }
    compact_messages(messages, max_chars, 0);
}

/// When `error` says that the request was longer than the model's context: the share of the request
/// to send instead, which leaves room for the answer.
pub fn too_long(error: &str) -> Option<f64> {
    const SIGNS: [&str; 5] = [
        "exceed_context_size",
        "context_length_exceeded",
        "available context size",
        "maximum context length",
        "context window",
    ];
    let lower = error.to_lowercase();
    if !SIGNS.iter().any(|s| lower.contains(s)) {
        return None;
    }
    // llama.cpp says both numbers.
    let number = |key: &str| -> Option<f64> {
        let rest = &lower[lower.find(key)? + key.len()..];
        let digits = rest.trim_start_matches(['"', '\\', ':', ' ']);
        digits[..digits.find(|c: char| !c.is_ascii_digit()).unwrap_or(digits.len())].parse().ok()
    };
    let share = match (number("n_ctx"), number("n_prompt_tokens")) {
        (Some(context), Some(prompt)) if prompt > 0.0 => context / prompt * 0.75,
        _ => 0.5,
    };
    Some(share.min(0.75))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn step(id: &str, args: Value, output: &str) -> [Value; 2] {
        let call = json!({"id": id, "type": "function", "function": {"name": "write_file", "arguments": args.to_string()}});
        [
            json!({"role": "assistant", "content": "", "tool_calls": [call]}),
            json!({"role": "tool", "tool_call_id": id, "content": output}),
        ]
    }

    #[test]
    fn compaction_keeps_recent() {
        let big = "x".repeat(1000);
        let mut msgs = vec![
            json!({"role":"tool","tool_call_id":"a","content":big.clone()}),
            json!({"role":"tool","tool_call_id":"b","content":big.clone()}),
        ];
        compact_messages(&mut msgs, 500, 1);
        assert!(msgs[0]["content"].as_str().unwrap().len() < 400);
        assert_eq!(msgs[1]["content"].as_str().unwrap().len(), 1000);
    }

    #[test]
    fn files_written_by_the_agent_count_and_shrink() {
        let args = json!({"path": "a.rs", "content": "é".repeat(5000)});
        let mut msgs = step("a", args.clone(), "ok").to_vec();
        msgs.extend(step("b", args, "ok"));
        assert!(total_chars(&msgs) > 20_000);
        compact_messages(&mut msgs, 1000, 2);
        let short: Value = serde_json::from_str(msgs[0]["tool_calls"][0]["function"]["arguments"].as_str().unwrap()).unwrap();
        assert_eq!(short["path"], "a.rs");
        assert!(short["content"].as_str().unwrap().ends_with("[older text omitted]"));
        assert!(message_chars(&msgs[2]) > 10_000, "the latest call stays whole");
    }

    #[test]
    fn oldest_turns_go_first_and_calls_keep_their_results() {
        let text = |role: &str, c: char| json!({"role": role, "content": c.to_string().repeat(1000)});
        let mut msgs = vec![json!({"role": "system", "content": "sys"})];
        for c in ['a', 'b', 'c'] {
            msgs.extend([text("user", c), text("assistant", c)]);
        }
        let last = json!({"role": "user", "content": "now this"});
        msgs.push(last.clone());
        for id in ["1", "2", "3"] {
            msgs.extend(step(id, json!({"path": "x"}), &"o".repeat(300)));
        }

        let mut some = msgs.clone();
        fit(&mut some, 3500);
        assert!(some[0]["content"].as_str().unwrap().contains("left out"));
        assert_eq!(some[1], text("user", 'c'), "a and b are gone, as whole turns");

        let mut most = msgs.clone();
        fit(&mut most, 700);
        assert_eq!(most[1], last);
        assert_eq!(most.len(), 4, "only the latest step is left: {most:#?}");
        assert_eq!(most[2]["tool_calls"][0]["id"], most[3]["tool_call_id"]);

        let whole = msgs.clone();
        fit(&mut msgs, 100_000);
        assert_eq!(msgs, whole);
    }

    #[test]
    fn recognizes_context_errors() {
        let llama = r#"model returned 400 Bad Request: {"error":{"code":400,"message":"request (163425 tokens) exceeds the available context size (131072 tokens), try increasing it","type":"exceed_context_size_error","n_prompt_tokens":163425,"n_ctx":131072}}"#;
        assert!((too_long(llama).unwrap() - 0.6015).abs() < 0.001);
        assert_eq!(too_long("model returned 400: This model's maximum context length is 8192 tokens."), Some(0.5));
        assert_eq!(too_long("model returned 400 Bad Request: model 'x' not found"), None);
    }
}
