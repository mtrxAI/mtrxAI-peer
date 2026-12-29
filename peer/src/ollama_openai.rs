//! Translation between the Ollama-native chat API (`/api/chat`, `/api/embeddings`) and the
//! OpenAI-compatible API (`/v1/chat/completions`, `/v1/embeddings`).
//!
//! Clients such as Open WebUI talk Ollama to the peer proxy, while many attached servers
//! (vLLM, llama.cpp, LM Studio, LocalAI, TGI, TensorRT-LLM, SGLang, hosted OpenAI, custom
//! endpoints) only speak the OpenAI dialect. Without translation, Ollama sampling options
//! (`options.num_predict`, `options.temperature`, ...) were silently dropped and tool calls,
//! images and JSON mode were lost.

use serde_json::{json, Map, Value};

/// Ollama `options` keys that map 1:1 onto a top-level OpenAI request field.
const OPTION_PASSTHROUGH: &[(&str, &str)] = &[
    ("temperature", "temperature"),
    ("top_p", "top_p"),
    ("seed", "seed"),
    ("stop", "stop"),
    ("frequency_penalty", "frequency_penalty"),
    ("presence_penalty", "presence_penalty"),
];

/// Ollama-only request fields that OpenAI-compatible servers do not understand.
const OLLAMA_ONLY_FIELDS: &[&str] = &[
    "options",
    "keep_alive",
    "format",
    "think",
    "template",
    "raw",
];

/// Convert an Ollama `/api/chat` request body into an OpenAI `/v1/chat/completions` body.
///
/// `stream` is resolved by the caller because Ollama defaults to streaming when the field is
/// absent while OpenAI defaults to non-streaming.
pub fn ollama_chat_request_to_openai(body: &Value, stream: bool) -> Value {
    let mut out = Map::new();
    if let Some(obj) = body.as_object() {
        for (key, value) in obj {
            if OLLAMA_ONLY_FIELDS.contains(&key.as_str()) || key == "messages" {
                continue;
            }
            out.insert(key.clone(), value.clone());
        }
    }

    if let Some(model) = out.get("model").and_then(|m| m.as_str()) {
        // llama.cpp router / inference-cell presets drop the `.gguf` suffix.
        if let Some(stripped) = model.strip_suffix(".gguf") {
            out.insert("model".to_string(), json!(stripped));
        }
    }

    let messages = body
        .get("messages")
        .and_then(|m| m.as_array())
        .map(|arr| arr.iter().map(ollama_message_to_openai).collect::<Vec<_>>())
        .unwrap_or_default();
    out.insert("messages".to_string(), Value::Array(messages));

    if let Some(options) = body.get("options").and_then(|o| o.as_object()) {
        if let Some(n) = options.get("num_predict").and_then(|v| v.as_i64()) {
            // Ollama: -1 = unlimited, -2 = fill context. Neither has an OpenAI equivalent.
            if n > 0 && !out.contains_key("max_tokens") {
                out.insert("max_tokens".to_string(), json!(n));
            }
        }
        for (ollama_key, openai_key) in OPTION_PASSTHROUGH {
            if let Some(v) = options.get(*ollama_key) {
                if !v.is_null() && !out.contains_key(*openai_key) {
                    out.insert((*openai_key).to_string(), v.clone());
                }
            }
        }
    }

    match body.get("format") {
        Some(Value::String(f)) if f == "json" => {
            out.insert(
                "response_format".to_string(),
                json!({ "type": "json_object" }),
            );
        }
        Some(schema @ Value::Object(_)) => {
            out.insert(
                "response_format".to_string(),
                json!({
                    "type": "json_schema",
                    "json_schema": { "name": "response", "schema": schema },
                }),
            );
        }
        _ => {}
    }

    out.insert("stream".to_string(), json!(stream));
    if stream {
        let opts = out
            .entry("stream_options".to_string())
            .or_insert_with(|| json!({}));
        if let Some(opts) = opts.as_object_mut() {
            opts.entry("include_usage".to_string())
                .or_insert(json!(true));
        }
    } else {
        out.remove("stream_options");
    }

    Value::Object(out)
}

fn ollama_message_to_openai(msg: &Value) -> Value {
    let Some(obj) = msg.as_object() else {
        return msg.clone();
    };
    let mut out = obj.clone();

    // Ollama: `images: [<base64>]` next to a string `content`.
    // OpenAI: `content: [{type:text}, {type:image_url}]`.
    if let Some(images) = out.remove("images").and_then(|v| v.as_array().cloned()) {
        if !images.is_empty() {
            let mut parts = Vec::new();
            match obj.get("content") {
                Some(Value::String(text)) if !text.is_empty() => {
                    parts.push(json!({ "type": "text", "text": text }));
                }
                Some(Value::Array(existing)) => parts.extend(existing.iter().cloned()),
                _ => {}
            }
            for img in images.iter().filter_map(|i| i.as_str()) {
                let url = if img.starts_with("data:") || img.starts_with("http") {
                    img.to_string()
                } else {
                    // Ollama images carry no type; it shows in their first bytes.
                    let mime = match img.get(..4) {
                        Some("/9j/") => "jpeg",
                        Some("UklG") => "webp",
                        Some("R0lG") => "gif",
                        _ => "png",
                    };
                    format!("data:image/{mime};base64,{img}")
                };
                parts.push(json!({ "type": "image_url", "image_url": { "url": url } }));
            }
            out.insert("content".to_string(), Value::Array(parts));
        }
    }

    // Ollama tool calls carry `arguments` as an object and have no id; OpenAI requires a JSON
    // string and an id/type.
    if let Some(calls) = out.get_mut("tool_calls").and_then(|v| v.as_array_mut()) {
        for (i, call) in calls.iter_mut().enumerate() {
            let Some(call_obj) = call.as_object_mut() else {
                continue;
            };
            call_obj
                .entry("id".to_string())
                .or_insert_with(|| json!(format!("call_{i}")));
            call_obj
                .entry("type".to_string())
                .or_insert_with(|| json!("function"));
            if let Some(func) = call_obj.get_mut("function").and_then(|f| f.as_object_mut()) {
                if let Some(args) = func.get("arguments") {
                    if !args.is_string() {
                        let encoded = serde_json::to_string(args).unwrap_or_default();
                        func.insert("arguments".to_string(), json!(encoded));
                    }
                }
            }
        }
    }

    // Ollama `tool` messages may name the tool via `tool_name`; OpenAI expects `tool_call_id`.
    if out.get("role").and_then(|r| r.as_str()) == Some("tool") {
        out.remove("tool_name");
    }

    Value::Object(out)
}

/// Decode an OpenAI tool-call `arguments` string into the JSON object Ollama clients expect.
fn decode_arguments(args: &Value) -> Value {
    match args {
        Value::String(s) if s.trim().is_empty() => json!({}),
        Value::String(s) => serde_json::from_str(s).unwrap_or_else(|_| json!({})),
        other => other.clone(),
    }
}

fn openai_tool_calls_to_ollama(calls: &[Value]) -> Vec<Value> {
    calls
        .iter()
        .filter_map(|c| {
            let func = c.get("function")?;
            let name = func.get("name")?.as_str()?;
            Some(json!({
                "function": {
                    "name": name,
                    "arguments": decode_arguments(func.get("arguments").unwrap_or(&Value::Null)),
                }
            }))
        })
        .collect()
}

fn finish_reason_to_done_reason(reason: Option<&str>) -> &'static str {
    match reason {
        Some("length") => "length",
        Some("tool_calls") | Some("function_call") => "stop",
        _ => "stop",
    }
}

/// Convert a non-streaming OpenAI chat completion into an Ollama `/api/chat` response.
pub fn openai_chat_response_to_ollama(resp: &Value, model: &str, created_at: &str) -> Value {
    let choice = resp
        .get("choices")
        .and_then(|c| c.as_array())
        .and_then(|arr| arr.first());
    let message = choice.and_then(|c| c.get("message"));
    let content = message
        .and_then(|m| m.get("content"))
        .and_then(|c| c.as_str())
        .unwrap_or("");

    let mut msg = json!({ "role": "assistant", "content": content });
    if let Some(reasoning) = message
        .and_then(|m| m.get("reasoning_content").or_else(|| m.get("reasoning")))
        .and_then(|r| r.as_str())
        .filter(|r| !r.is_empty())
    {
        msg["thinking"] = json!(reasoning);
    }
    if let Some(calls) = message
        .and_then(|m| m.get("tool_calls"))
        .and_then(|t| t.as_array())
    {
        let converted = openai_tool_calls_to_ollama(calls);
        if !converted.is_empty() {
            msg["tool_calls"] = Value::Array(converted);
        }
    }

    let mut out = json!({
        "model": model,
        "created_at": created_at,
        "message": msg,
        "done": true,
        "done_reason": finish_reason_to_done_reason(
            choice.and_then(|c| c.get("finish_reason")).and_then(|f| f.as_str())
        ),
    });
    if let Some(usage) = resp.get("usage") {
        if let Some(p) = usage.get("prompt_tokens").and_then(|v| v.as_u64()) {
            out["prompt_eval_count"] = json!(p);
        }
        if let Some(c) = usage.get("completion_tokens").and_then(|v| v.as_u64()) {
            out["eval_count"] = json!(c);
        }
    }
    out
}

/// Accumulates OpenAI streaming tool-call deltas (which arrive fragmented by `index`) so they
/// can be emitted as one complete Ollama `message.tool_calls` chunk.
#[derive(Debug, Default)]
pub struct StreamToolCallAccumulator {
    calls: Vec<(String, String)>,
}

impl StreamToolCallAccumulator {
    pub fn push_chunk(&mut self, chunk: &Value) {
        let Some(deltas) = chunk
            .get("choices")
            .and_then(|c| c.as_array())
            .and_then(|arr| arr.first())
            .and_then(|c| c.get("delta"))
            .and_then(|d| d.get("tool_calls"))
            .and_then(|t| t.as_array())
        else {
            return;
        };
        for delta in deltas {
            let idx = delta
                .get("index")
                .and_then(|i| i.as_u64())
                .map(|i| i as usize)
                .unwrap_or(self.calls.len().saturating_sub(1));
            while self.calls.len() <= idx {
                self.calls.push((String::new(), String::new()));
            }
            if let Some(func) = delta.get("function") {
                if let Some(name) = func.get("name").and_then(|n| n.as_str()) {
                    self.calls[idx].0.push_str(name);
                }
                match func.get("arguments") {
                    Some(Value::String(s)) => self.calls[idx].1.push_str(s),
                    Some(v @ Value::Object(_)) => {
                        self.calls[idx].1 = serde_json::to_string(v).unwrap_or_default()
                    }
                    _ => {}
                }
            }
        }
    }

    /// Returns an Ollama stream chunk carrying the accumulated tool calls, if any.
    pub fn take_ollama_chunk(&mut self, model: &str) -> Option<Value> {
        let calls: Vec<Value> = std::mem::take(&mut self.calls)
            .into_iter()
            .filter(|(name, _)| !name.is_empty())
            .map(|(name, args)| {
                json!({
                    "function": {
                        "name": name,
                        "arguments": decode_arguments(&json!(args)),
                    }
                })
            })
            .collect();
        if calls.is_empty() {
            return None;
        }
        Some(json!({
            "model": model,
            "message": { "role": "assistant", "content": "", "tool_calls": calls },
            "done": false,
        }))
    }
}

/// Convert a legacy Ollama `/api/embeddings` body (`{model, prompt}`) to OpenAI `/v1/embeddings`.
pub fn ollama_embeddings_request_to_openai(body: &Value) -> Value {
    let input = body
        .get("prompt")
        .or_else(|| body.get("input"))
        .cloned()
        .unwrap_or(json!(""));
    let mut out = json!({ "input": input });
    if let Some(model) = body.get("model") {
        out["model"] = model.clone();
    }
    out
}

/// Convert an OpenAI `/v1/embeddings` response to the legacy Ollama `{embedding: [...]}` shape.
pub fn openai_embeddings_response_to_ollama(resp: &Value) -> Value {
    let embedding = resp
        .get("data")
        .and_then(|d| d.as_array())
        .and_then(|arr| arr.first())
        .and_then(|e| e.get("embedding"))
        .cloned()
        .unwrap_or_else(|| json!([]));
    json!({ "embedding": embedding })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_ollama_options_to_openai_fields() {
        let body = json!({
            "model": "qwen.gguf",
            "messages": [{ "role": "user", "content": "hi" }],
            "keep_alive": "5m",
            "options": { "num_predict": 128, "temperature": 0.2, "top_p": 0.9, "num_ctx": 8192, "stop": ["\n"] },
        });
        let out = ollama_chat_request_to_openai(&body, false);
        assert_eq!(out["model"], "qwen");
        assert_eq!(out["max_tokens"], 128);
        assert_eq!(out["temperature"], 0.2);
        assert_eq!(out["top_p"], 0.9);
        assert_eq!(out["stop"], json!(["\n"]));
        assert_eq!(out["stream"], false);
        assert!(out.get("options").is_none());
        assert!(out.get("keep_alive").is_none());
        assert!(out.get("stream_options").is_none());
    }

    #[test]
    fn unlimited_num_predict_is_not_mapped() {
        let body = json!({ "model": "m", "messages": [], "options": { "num_predict": -1 } });
        let out = ollama_chat_request_to_openai(&body, true);
        assert!(out.get("max_tokens").is_none());
        assert_eq!(out["stream_options"]["include_usage"], true);
    }

    #[test]
    fn json_format_becomes_response_format() {
        let body = json!({ "model": "m", "messages": [], "format": "json" });
        let out = ollama_chat_request_to_openai(&body, false);
        assert_eq!(out["response_format"]["type"], "json_object");

        let schema = json!({ "type": "object", "properties": { "a": { "type": "string" } } });
        let body = json!({ "model": "m", "messages": [], "format": schema });
        let out = ollama_chat_request_to_openai(&body, false);
        assert_eq!(out["response_format"]["type"], "json_schema");
        assert_eq!(out["response_format"]["json_schema"]["schema"], schema);
    }

    #[test]
    fn images_become_image_url_parts() {
        let body = json!({
            "model": "llava",
            "messages": [{ "role": "user", "content": "what is this?", "images": ["AAAA"] }],
        });
        let out = ollama_chat_request_to_openai(&body, false);
        let content = out["messages"][0]["content"].as_array().unwrap();
        assert_eq!(
            content[0],
            json!({ "type": "text", "text": "what is this?" })
        );
        assert_eq!(content[1]["image_url"]["url"], "data:image/png;base64,AAAA");
        assert!(out["messages"][0].get("images").is_none());
    }

    #[test]
    fn assistant_tool_call_arguments_are_stringified() {
        let body = json!({
            "model": "m",
            "messages": [{
                "role": "assistant",
                "content": "",
                "tool_calls": [{ "function": { "name": "get_weather", "arguments": { "city": "Rome" } } }]
            }],
        });
        let out = ollama_chat_request_to_openai(&body, false);
        let call = &out["messages"][0]["tool_calls"][0];
        assert_eq!(call["type"], "function");
        assert_eq!(call["id"], "call_0");
        assert_eq!(call["function"]["arguments"], r#"{"city":"Rome"}"#);
    }

    #[test]
    fn response_with_tool_calls_and_usage() {
        let resp = json!({
            "choices": [{
                "message": {
                    "role": "assistant",
                    "content": null,
                    "tool_calls": [{ "id": "c1", "type": "function",
                        "function": { "name": "get_weather", "arguments": "{\"city\":\"Rome\"}" } }]
                },
                "finish_reason": "tool_calls"
            }],
            "usage": { "prompt_tokens": 11, "completion_tokens": 7 }
        });
        let out = openai_chat_response_to_ollama(&resp, "m", "now");
        assert_eq!(out["message"]["content"], "");
        assert_eq!(
            out["message"]["tool_calls"][0]["function"]["arguments"]["city"],
            "Rome"
        );
        assert_eq!(out["prompt_eval_count"], 11);
        assert_eq!(out["eval_count"], 7);
        assert_eq!(out["done"], true);
    }

    #[test]
    fn length_finish_reason_maps_to_done_reason() {
        let resp =
            json!({ "choices": [{ "message": { "content": "abc" }, "finish_reason": "length" }] });
        let out = openai_chat_response_to_ollama(&resp, "m", "now");
        assert_eq!(out["done_reason"], "length");
        assert_eq!(out["message"]["content"], "abc");
    }

    #[test]
    fn accumulates_fragmented_stream_tool_calls() {
        let mut acc = StreamToolCallAccumulator::default();
        acc.push_chunk(&json!({ "choices": [{ "delta": { "tool_calls": [
            { "index": 0, "id": "c1", "function": { "name": "get_weather", "arguments": "" } }
        ] } }] }));
        acc.push_chunk(&json!({ "choices": [{ "delta": { "tool_calls": [
            { "index": 0, "function": { "arguments": "{\"city\":" } }
        ] } }] }));
        acc.push_chunk(&json!({ "choices": [{ "delta": { "tool_calls": [
            { "index": 0, "function": { "arguments": "\"Rome\"}" } }
        ] } }] }));
        let chunk = acc.take_ollama_chunk("m").unwrap();
        let call = &chunk["message"]["tool_calls"][0]["function"];
        assert_eq!(call["name"], "get_weather");
        assert_eq!(call["arguments"]["city"], "Rome");
        assert!(acc.take_ollama_chunk("m").is_none());
    }

    #[test]
    fn embeddings_roundtrip() {
        let req = ollama_embeddings_request_to_openai(&json!({ "model": "e", "prompt": "hello" }));
        assert_eq!(req, json!({ "model": "e", "input": "hello" }));
        let resp = openai_embeddings_response_to_ollama(&json!({
            "data": [{ "embedding": [0.1, 0.2] }]
        }));
        assert_eq!(resp, json!({ "embedding": [0.1, 0.2] }));
    }
}
