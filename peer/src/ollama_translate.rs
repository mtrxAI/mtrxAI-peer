//! Incremental OpenAI chat-completions → Ollama `/api/chat` response translation.
//!
//! Remote clients speak Ollama `/api/chat`; inference cells (llama.cpp) only expose
//! `/v1/chat/completions`. The provider translates plaintext responses in
//! `forward_chat_stream`; for sealed requests only the consumer can see the response, so it
//! translates after opening the envelope. Mirrors the provider's translation; merge the two
//! once the shared `ollama_openai` module lands.

use crate::token_usage::{extract_openai_stream_text, parse_usage_from_value, TokenUsage};
use serde_json::{json, Value};

pub struct OllamaChatTranslator {
    model: String,
    sse: bool,
    line_buf: Vec<u8>,
    body: Vec<u8>,
    usage: Option<TokenUsage>,
    saw_done: bool,
    finished: bool,
}

impl OllamaChatTranslator {
    /// `content_type` is the upstream response content type: `text/event-stream` selects the
    /// streaming translation, anything else is treated as one JSON completion.
    pub fn new(model: &str, content_type: &str) -> Self {
        Self {
            model: model.to_string(),
            sse: content_type.contains("text/event-stream"),
            line_buf: Vec::new(),
            body: Vec::new(),
            usage: None,
            saw_done: false,
            finished: false,
        }
    }

    /// Feed upstream bytes; returns Ollama NDJSON lines (each ends with `\n`).
    pub fn push(&mut self, bytes: &[u8]) -> Vec<String> {
        if self.finished || self.saw_done {
            return Vec::new();
        }
        if !self.sse {
            self.body.extend_from_slice(bytes);
            return Vec::new();
        }
        self.line_buf.extend_from_slice(bytes);
        let mut out = Vec::new();
        while let Some(pos) = self.line_buf.iter().position(|b| *b == b'\n') {
            let line: Vec<u8> = self.line_buf.drain(..=pos).collect();
            if let Some(o) = self.sse_line(&String::from_utf8_lossy(&line)) {
                out.push(o);
            }
            if self.saw_done {
                self.line_buf.clear();
                break;
            }
        }
        out
    }

    /// Upstream finished: returns the trailing Ollama object(s).
    pub fn finish(&mut self) -> Vec<String> {
        if self.finished {
            return Vec::new();
        }
        self.finished = true;
        if !self.sse {
            let parsed: Value = serde_json::from_slice(&self.body).unwrap_or(Value::Null);
            let content = parsed
                .get("choices")
                .and_then(|c| c.as_array())
                .and_then(|arr| arr.first())
                .and_then(|c0| c0.get("message"))
                .and_then(|m| m.get("content"))
                .and_then(|c| c.as_str())
                .unwrap_or("");
            let mut out = json!({
                "model": self.model,
                "created_at": chrono::Utc::now().to_rfc3339(),
                "message": { "role": "assistant", "content": content },
                "done": true,
            });
            if let Some(usage) = parse_usage_from_value(&parsed) {
                out["prompt_eval_count"] = json!(usage.prompt_tokens);
                out["eval_count"] = json!(usage.completion_tokens);
            }
            return vec![serde_json::to_string(&out).unwrap_or_default()];
        }
        let mut out = Vec::new();
        if !self.saw_done && !self.line_buf.is_empty() {
            let rest = std::mem::take(&mut self.line_buf);
            if let Some(o) = self.sse_line(&String::from_utf8_lossy(&rest)) {
                out.push(o);
            }
        }
        let mut done = json!({ "model": self.model, "done": true });
        if let Some(usage) = &self.usage {
            done["prompt_eval_count"] = json!(usage.prompt_tokens);
            done["eval_count"] = json!(usage.completion_tokens);
        }
        out.push(serde_json::to_string(&done).unwrap_or_default() + "\n");
        out
    }

    fn sse_line(&mut self, raw: &str) -> Option<String> {
        let line = raw.trim();
        let payload = line.strip_prefix("data:")?.trim();
        if payload == "[DONE]" {
            self.saw_done = true;
            return None;
        }
        let parsed: Value = serde_json::from_str(payload).unwrap_or(Value::Null);
        if let Some(usage) = parse_usage_from_value(&parsed) {
            self.usage = Some(usage);
            return None;
        }
        let delta = extract_openai_stream_text(&parsed)?;
        let out = json!({
            "model": self.model,
            "message": { "role": "assistant", "content": delta },
            "done": false
        });
        Some(serde_json::to_string(&out).unwrap_or_default() + "\n")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn translates_sse_stream_split_across_chunks() {
        let mut t = OllamaChatTranslator::new("m", "text/event-stream");
        let mut out = Vec::new();
        out.extend(t.push(b"data: {\"choices\":[{\"delta\":{\"content\":\"Hel"));
        out.extend(t.push(b"lo\"}}]}\n\ndata: {\"choices\":[],\"usage\":{\"prompt_tokens\":3,\"completion_tokens\":2}}\n"));
        out.extend(t.push(b"data: [DONE]\n"));
        out.extend(t.finish());
        assert_eq!(out.len(), 2);
        let first: Value = serde_json::from_str(out[0].trim()).unwrap();
        assert_eq!(first["message"]["content"], "Hello");
        assert_eq!(first["done"], false);
        let last: Value = serde_json::from_str(out[1].trim()).unwrap();
        assert_eq!(last["done"], true);
        assert_eq!(last["prompt_eval_count"], 3);
        assert_eq!(last["eval_count"], 2);
    }

    #[test]
    fn translates_single_json_completion() {
        let mut t = OllamaChatTranslator::new("m", "application/json");
        assert!(t
            .push(br#"{"choices":[{"message":{"content":"hi"}}],"usage":{"prompt_tokens":1,"completion_tokens":1}}"#)
            .is_empty());
        let out = t.finish();
        let v: Value = serde_json::from_str(&out[0]).unwrap();
        assert_eq!(v["message"]["content"], "hi");
        assert_eq!(v["done"], true);
    }
}
