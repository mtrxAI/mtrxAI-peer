//! Minimal MCP (Model Context Protocol) client for agent sessions.
//!
//! - `stdio` servers run **inside the session sandbox** (`docker exec -i`), so they see the same
//!   mounts and network policy as the agent.
//! - `http` servers use the Streamable HTTP transport (JSON or SSE responses, `Mcp-Session-Id`).
//!
//! Tools are exposed to the model as `mcp__<server>__<tool>`.

use super::sandbox::SandboxSpec;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout};
use tokio::sync::Mutex;

pub const PROTOCOL_VERSION: &str = "2025-06-18";
/// Name of the MCP server built into the peer (see [`super::self_config`]).
pub const BUILTIN_SERVER: &str = "mtrxai";
const INIT_TIMEOUT: Duration = Duration::from_secs(90);
const CALL_TIMEOUT: Duration = Duration::from_secs(300);
const MAX_LINE_BYTES: usize = 8 * 1024 * 1024;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum McpTransport {
    Stdio,
    Http,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct McpServerConfig {
    pub name: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    pub transport: McpTransport,
    /// stdio: command run inside the sandbox (e.g. `npx`), with `args`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub env: HashMap<String, String>,
    /// http: endpoint URL.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default)]
    pub headers: HashMap<String, String>,
    /// Its tools run without approval, also in read-only sessions. Otherwise every call is asked to
    /// the user, whatever the approvals of the session or project.
    #[serde(default)]
    pub trusted: bool,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize)]
pub struct McpTool {
    pub server: String,
    pub name: String,
    /// Name exposed to the model.
    pub qualified: String,
    pub description: String,
    pub input_schema: Value,
    pub trusted: bool,
}

impl McpTool {
    /// As offered to the model.
    pub fn definition(&self) -> Value {
        json!({
            "type": "function",
            "function": {
                "name": self.qualified,
                "description": format!("[MCP {}] {}", self.server, self.description),
                "parameters": self.input_schema,
            }
        })
    }
}

pub fn qualified_name(server: &str, tool: &str) -> String {
    let clean = |s: &str| -> String {
        s.chars()
            .map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' { c } else { '_' })
            .collect()
    };
    let mut q = format!("mcp__{}__{}", clean(server), clean(tool));
    q.truncate(64);
    q
}

pub fn validate_config(c: &McpServerConfig) -> Result<(), String> {
    if c.name.trim().is_empty() || c.name.contains("__") {
        return Err("MCP server name must be non-empty and must not contain '__'".into());
    }
    if c.name == BUILTIN_SERVER {
        return Err(format!("the MCP server name '{BUILTIN_SERVER}' is reserved"));
    }
    match c.transport {
        McpTransport::Stdio => {
            if c.command.as_deref().map(str::trim).unwrap_or("").is_empty() {
                return Err(format!("MCP server '{}' needs a command", c.name));
            }
        }
        McpTransport::Http => {
            let url = c.url.as_deref().unwrap_or("");
            if !(url.starts_with("http://") || url.starts_with("https://")) {
                return Err(format!("MCP server '{}' needs an http(s) url", c.name));
            }
        }
    }
    Ok(())
}

struct StdioConn {
    _child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
}

enum Conn {
    Stdio(Box<StdioConn>),
    Http {
        http: reqwest::Client,
        url: String,
        headers: HashMap<String, String>,
        session_id: Option<String>,
    },
}

pub struct McpClient {
    pub config: McpServerConfig,
    conn: Mutex<Conn>,
    next_id: AtomicU64,
    pub tools: Vec<McpTool>,
}

fn rpc(id: u64, method: &str, params: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params})
}

/// Extract the response for `id` from an SSE body.
pub fn sse_find_response(body: &str, id: u64) -> Option<Value> {
    let mut data = String::new();
    let mut found = None;
    let mut flush = |data: &mut String| {
        if !data.is_empty() {
            if let Ok(v) = serde_json::from_str::<Value>(data) {
                if v.get("id").and_then(|i| i.as_u64()) == Some(id) {
                    found = Some(v);
                }
            }
            data.clear();
        }
    };
    for line in body.lines() {
        if let Some(d) = line.strip_prefix("data:") {
            if !data.is_empty() {
                data.push('\n');
            }
            data.push_str(d.trim_start());
        } else if line.trim().is_empty() {
            flush(&mut data);
        }
    }
    flush(&mut data);
    found
}

/// Flatten an MCP `tools/call` result into text for the model.
pub fn result_to_text(result: &Value) -> (bool, String) {
    let is_error = result.get("isError").and_then(|v| v.as_bool()).unwrap_or(false);
    let mut out = String::new();
    if let Some(items) = result.get("content").and_then(|c| c.as_array()) {
        for item in items {
            match item.get("type").and_then(|t| t.as_str()) {
                Some("text") => out.push_str(item.get("text").and_then(|t| t.as_str()).unwrap_or("")),
                Some("image") => out.push_str("[image omitted]"),
                Some("audio") => out.push_str("[audio omitted]"),
                Some("resource") => {
                    let r = &item["resource"];
                    out.push_str(r.get("text").and_then(|t| t.as_str()).unwrap_or_else(|| {
                        r.get("uri").and_then(|u| u.as_str()).unwrap_or("[resource]")
                    }));
                }
                Some("resource_link") => {
                    out.push_str(item.get("uri").and_then(|u| u.as_str()).unwrap_or("[resource]"))
                }
                _ => out.push_str(&item.to_string()),
            }
            out.push('\n');
        }
    }
    if out.trim().is_empty() {
        if let Some(sc) = result.get("structuredContent") {
            out = sc.to_string();
        }
    }
    (is_error, out.trim_end().to_string())
}

impl McpClient {
    pub async fn connect(config: McpServerConfig, spec: &SandboxSpec, http: &reqwest::Client) -> Result<Self, String> {
        validate_config(&config)?;
        let conn = match config.transport {
            McpTransport::Stdio => {
                let mut argv: Vec<&str> = vec![config.command.as_deref().unwrap_or_default()];
                argv.extend(config.args.iter().map(String::as_str));
                let env: Vec<(String, String)> = config.env.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
                let mut cmd = super::sandbox::exec_command(spec, &argv, true, &env)?;
                cmd.stdin(Stdio::piped())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::null())
                    .kill_on_drop(true);
                let mut child = cmd.spawn().map_err(|e| format!("cannot start MCP server: {e}"))?;
                let stdin = child.stdin.take().ok_or("no stdin")?;
                let stdout = BufReader::new(child.stdout.take().ok_or("no stdout")?);
                Conn::Stdio(Box::new(StdioConn { _child: child, stdin, stdout }))
            }
            McpTransport::Http => return Self::connect_remote(config, http).await,
        };
        Self::handshake(config, conn).await?.with_tools().await
    }

    /// Connect to an `http` server without listing its tools, for callers that know which one they want.
    pub async fn connect_http(config: McpServerConfig, http: &reqwest::Client) -> Result<Self, String> {
        validate_config(&config)?;
        let conn = Conn::Http {
            http: http.clone(),
            url: config.url.clone().unwrap_or_default(),
            headers: config.headers.clone(),
            session_id: None,
        };
        Self::handshake(config, conn).await
    }

    /// Connect to an `http` server.
    pub async fn connect_remote(config: McpServerConfig, http: &reqwest::Client) -> Result<Self, String> {
        Self::connect_http(config, http).await?.with_tools().await
    }

    async fn with_tools(mut self) -> Result<Self, String> {
        self.tools = self.list_tools().await?;
        Ok(self)
    }

    async fn handshake(config: McpServerConfig, conn: Conn) -> Result<Self, String> {
        let client = Self { config, conn: Mutex::new(conn), next_id: AtomicU64::new(1), tools: Vec::new() };
        client
            .request(
                "initialize",
                json!({
                    "protocolVersion": PROTOCOL_VERSION,
                    "capabilities": {},
                    "clientInfo": {"name": "mtrxai-peer", "version": env!("CARGO_PKG_VERSION")},
                }),
                INIT_TIMEOUT,
            )
            .await?;
        client.notify("notifications/initialized", json!({})).await?;
        Ok(client)
    }

    async fn list_tools(&self) -> Result<Vec<McpTool>, String> {
        let mut tools = Vec::new();
        let mut cursor: Option<String> = None;
        for _ in 0..20 {
            let params = match &cursor {
                Some(c) => json!({"cursor": c}),
                None => json!({}),
            };
            let r = self.request("tools/list", params, INIT_TIMEOUT).await?;
            for t in r.get("tools").and_then(|t| t.as_array()).cloned().unwrap_or_default() {
                let Some(name) = t.get("name").and_then(|n| n.as_str()) else { continue };
                tools.push(McpTool {
                    server: self.config.name.clone(),
                    name: name.to_string(),
                    qualified: qualified_name(&self.config.name, name),
                    description: t.get("description").and_then(|d| d.as_str()).unwrap_or("").chars().take(1000).collect(),
                    input_schema: t
                        .get("inputSchema")
                        .cloned()
                        .map(crate::agent_compat::clean_schema)
                        .unwrap_or_else(|| json!({"type": "object", "properties": {}})),
                    trusted: self.config.trusted,
                });
            }
            cursor = r.get("nextCursor").and_then(|c| c.as_str()).map(str::to_string);
            if cursor.is_none() {
                break;
            }
        }
        Ok(tools)
    }

    pub async fn call_tool(&self, name: &str, args: &Value) -> Result<(bool, String), String> {
        let r = self
            .request("tools/call", json!({"name": name, "arguments": args}), CALL_TIMEOUT)
            .await?;
        Ok(result_to_text(&r))
    }

    async fn notify(&self, method: &str, params: Value) -> Result<(), String> {
        let msg = json!({"jsonrpc": "2.0", "method": method, "params": params});
        let mut conn = self.conn.lock().await;
        match &mut *conn {
            Conn::Stdio(c) => write_line(&mut c.stdin, &msg).await,
            Conn::Http { http, url, headers, session_id } => {
                let _ = http_post(http, url, headers, session_id.as_deref(), &msg, Duration::from_secs(30)).await?;
                Ok(())
            }
        }
    }

    async fn request(&self, method: &str, params: Value, timeout: Duration) -> Result<Value, String> {
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        let msg = rpc(id, method, params);
        let mut conn = self.conn.lock().await;
        let response = match &mut *conn {
            Conn::Stdio(c) => {
                write_line(&mut c.stdin, &msg).await?;
                tokio::time::timeout(timeout, read_response(c, id))
                    .await
                    .map_err(|_| format!("MCP server '{}' timed out on {method}", self.config.name))??
            }
            Conn::Http { http, url, headers, session_id } => {
                let (resp, sid, body) = http_post(http, url, headers, session_id.as_deref(), &msg, timeout).await?;
                if let Some(sid) = sid {
                    *session_id = Some(sid);
                }
                let ctype = resp.unwrap_or_default();
                if ctype.contains("text/event-stream") {
                    sse_find_response(&body, id).ok_or("MCP server sent no response")?
                } else {
                    serde_json::from_str(&body).map_err(|e| format!("invalid MCP response: {e}"))?
                }
            }
        };
        if let Some(err) = response.get("error") {
            return Err(format!(
                "MCP error from '{}': {}",
                self.config.name,
                err.get("message").and_then(|m| m.as_str()).unwrap_or(&err.to_string())
            ));
        }
        Ok(response.get("result").cloned().unwrap_or(Value::Null))
    }
}

async fn write_line(stdin: &mut ChildStdin, msg: &Value) -> Result<(), String> {
    let mut line = msg.to_string();
    line.push('\n');
    stdin.write_all(line.as_bytes()).await.map_err(|e| format!("MCP write failed: {e}"))?;
    stdin.flush().await.map_err(|e| format!("MCP write failed: {e}"))
}

async fn read_response(c: &mut StdioConn, id: u64) -> Result<Value, String> {
    let mut line = String::new();
    loop {
        line.clear();
        let n = c.stdout.read_line(&mut line).await.map_err(|e| format!("MCP read failed: {e}"))?;
        if n == 0 {
            return Err("MCP server exited".into());
        }
        if line.len() > MAX_LINE_BYTES {
            return Err("MCP message too large".into());
        }
        let Ok(v) = serde_json::from_str::<Value>(line.trim()) else { continue };
        if v.get("id").and_then(|i| i.as_u64()) == Some(id) && v.get("method").is_none() {
            return Ok(v);
        }
        // Server → client requests (ping, roots/list, sampling…): answer minimally.
        if let (Some(req_id), Some(method)) = (v.get("id"), v.get("method").and_then(|m| m.as_str())) {
            let reply = match method {
                "ping" => json!({"jsonrpc": "2.0", "id": req_id, "result": {}}),
                "roots/list" => json!({"jsonrpc": "2.0", "id": req_id, "result": {"roots": []}}),
                _ => json!({"jsonrpc": "2.0", "id": req_id, "error": {"code": -32601, "message": "not supported"}}),
            };
            write_line(&mut c.stdin, &reply).await?;
        }
    }
}

/// Returns (content-type, Mcp-Session-Id, body).
async fn http_post(
    http: &reqwest::Client,
    url: &str,
    headers: &HashMap<String, String>,
    session_id: Option<&str>,
    msg: &Value,
    timeout: Duration,
) -> Result<(Option<String>, Option<String>, String), String> {
    let mut req = http
        .post(url)
        .header("Accept", "application/json, text/event-stream")
        .header("MCP-Protocol-Version", PROTOCOL_VERSION)
        .json(msg)
        .timeout(timeout);
    for (k, v) in headers {
        req = req.header(k.as_str(), v.as_str());
    }
    if let Some(sid) = session_id {
        req = req.header("Mcp-Session-Id", sid);
    }
    let res = req.send().await.map_err(|e| format!("MCP server unreachable: {e}"))?;
    let status = res.status();
    let ctype = res.headers().get("content-type").and_then(|v| v.to_str().ok()).map(str::to_string);
    let sid = res.headers().get("mcp-session-id").and_then(|v| v.to_str().ok()).map(str::to_string);
    let body = res.text().await.unwrap_or_default();
    if !status.is_success() {
        let p: String = body.chars().take(300).collect();
        return Err(format!("MCP server returned {status}: {p}"));
    }
    Ok((ctype, sid, body))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_validation() {
        assert_eq!(qualified_name("git hub", "list.repos"), "mcp__git_hub__list_repos");
        let ok = McpServerConfig {
            name: "fs".into(), enabled: true, transport: McpTransport::Stdio,
            command: Some("npx".into()), args: vec![], env: HashMap::new(), url: None,
            headers: HashMap::new(), trusted: false,
        };
        assert!(validate_config(&ok).is_ok());
        let mut bad = ok.clone();
        bad.name = "a__b".into();
        assert!(validate_config(&bad).is_err());
        let mut http = ok.clone();
        http.transport = McpTransport::Http;
        assert!(validate_config(&http).is_err());
        http.url = Some("https://x/mcp".into());
        assert!(validate_config(&http).is_ok());
    }

    #[test]
    fn sse_and_results() {
        let body = "event: message\ndata: {\"jsonrpc\":\"2.0\",\"method\":\"notifications/progress\"}\n\nevent: message\ndata: {\"jsonrpc\":\"2.0\",\"id\":3,\"result\":{\"ok\":1}}\n\n";
        assert_eq!(sse_find_response(body, 3).unwrap()["result"]["ok"], 1);
        assert!(sse_find_response(body, 4).is_none());
        let (err, text) = result_to_text(&json!({"content":[{"type":"text","text":"hi"},{"type":"image","data":"x"}],"isError":true}));
        assert!(err);
        assert_eq!(text, "hi\n[image omitted]");
    }
}
