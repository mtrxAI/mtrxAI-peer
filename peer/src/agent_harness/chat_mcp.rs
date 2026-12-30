//! MCP servers in the Chat page. It follows the global settings: every enabled server is offered to
//! the model, and those that ask first do so in the conversation (see [`crate::chat_tools`]).
//!
//! Connections are kept between messages, because a `stdio` server can take many seconds to start.
//! Such servers run in a sandbox of their own, made like the one of an agent session without
//! folders and gone when the chat is not used for a while: nothing should be kept there.

use super::config::now_secs;
use super::mcp::{validate_config, McpClient, McpServerConfig, McpTool, McpTransport};
use super::runtime::ExecutionMode;
use super::sandbox::{self, container_name_for, SandboxSpec};
use super::session::{SessionMeta, SessionStatus};
use super::{harness, AgentHarness};
use crate::llm_proxy::ProxyState;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::{watch, Mutex};

/// How long a message waits for servers that are still starting. They are ready for a later one.
const START_WAIT: Duration = Duration::from_secs(15);
/// How long a server that failed is left alone.
const RETRY_AFTER: Duration = Duration::from_secs(30);
const IDLE: Duration = Duration::from_secs(20 * 60);
const SANDBOX_ID: &str = "chatmcp";

type Connected = Option<Result<Arc<McpClient>, String>>;

struct Connection {
    config: McpServerConfig,
    state: watch::Receiver<Connected>,
    since: Instant,
    used: Instant,
}

impl Connection {
    fn failed(&self) -> bool {
        // The sender is gone without a result only if connecting panicked.
        match &*self.state.borrow() {
            Some(r) => r.is_err(),
            None => self.state.has_changed().is_err(),
        }
    }
}

#[derive(Default)]
pub struct ChatMcp {
    connections: Mutex<HashMap<String, Connection>>,
    /// The sandbox in use. Held while it starts, so that servers do not start it twice.
    sandbox: Mutex<Option<SandboxSpec>>,
}

/// What a chat message can use.
#[derive(Default)]
pub struct ChatServers {
    harness: Option<Arc<AgentHarness>>,
    tools: Vec<McpTool>,
    /// Server and reason.
    pub problems: Vec<(String, String)>,
}

/// The enabled servers, connected.
pub async fn servers(state: &ProxyState) -> ChatServers {
    let h = harness(state);
    let wanted: Vec<McpServerConfig> = h.config.read().await.mcp_servers.iter().filter(|s| s.enabled).cloned().collect();
    let waiting: Vec<_> = {
        let mut open = h.chat_mcp.connections.lock().await;
        open.retain(|name, c| wanted.iter().any(|s| s.name == *name && same_connection(s, &c.config)));
        wanted.iter().map(|s| (s.name.clone(), h.connection(&mut open, s))).collect()
    };
    let deadline = tokio::time::Instant::now() + START_WAIT;
    let mut out = ChatServers { harness: Some(h), ..Default::default() };
    for (name, state) in waiting {
        match tokio::time::timeout_at(deadline, connected(state)).await {
            Ok(Ok(client)) => out.tools.extend(client.tools.iter().cloned()),
            Ok(Err(e)) => out.problems.push((name, e)),
            Err(_) => out.problems.push((name, "it is still starting. Its tools will be there for one of your next messages".into())),
        }
    }
    out
}

/// Whether a connection made with `a` serves `b` too: what only this peer looks at does not matter.
fn same_connection(a: &McpServerConfig, b: &McpServerConfig) -> bool {
    let key = |c: &McpServerConfig| McpServerConfig { trusted: false, enabled: true, ..c.clone() };
    key(a) == key(b)
}

async fn connected(mut state: watch::Receiver<Connected>) -> Result<Arc<McpClient>, String> {
    let r = state.wait_for(Option::is_some).await.map_err(|_| "it could not be started".to_string())?;
    r.clone().expect("checked")
}

impl ChatServers {
    pub fn tools(&self) -> &[McpTool] {
        &self.tools
    }

    pub fn find(&self, qualified: &str) -> Option<&McpTool> {
        self.tools.iter().find(|t| t.qualified == qualified)
    }

    /// Whether calls to `server` need the user's approval, by the settings as they are now.
    pub async fn asks_first(&self, server: &str) -> bool {
        match &self.harness {
            Some(h) => h.mcp_access(server).await != Some(true),
            None => true,
        }
    }

    pub async fn call(&self, tool: &McpTool, args: &Value) -> Result<String, String> {
        let h = self.harness.clone().ok_or("no MCP servers")?;
        let (server, name, args) = (tool.server.clone(), tool.name.clone(), args.clone());
        // On its own, so that stopping the reply does not cut a message to the server in two.
        tokio::spawn(async move { h.chat_mcp_call(&server, &name, &args).await })
            .await
            .map_err(|e| format!("the call was interrupted: {e}"))?
    }
}

impl AgentHarness {
    /// `None` when the server is gone or switched off, else whether it runs without asking.
    pub async fn mcp_access(&self, server: &str) -> Option<bool> {
        let cfg = self.config.read().await;
        cfg.mcp_servers.iter().find(|s| s.name == server && s.enabled).map(|s| s.trusted)
    }

    /// The open connection to `s`, or a new one.
    fn connection(self: &Arc<Self>, open: &mut HashMap<String, Connection>, s: &McpServerConfig) -> watch::Receiver<Connected> {
        if let Some(c) = open.get_mut(&s.name) {
            if !(c.failed() && c.since.elapsed() > RETRY_AFTER) {
                c.used = Instant::now();
                return c.state.clone();
            }
        }
        if open.is_empty() {
            tokio::spawn(self.clone().close_idle_connections());
        }
        let (tx, state) = watch::channel(None);
        let now = Instant::now();
        open.insert(s.name.clone(), Connection { config: s.clone(), state: state.clone(), since: now, used: now });
        let (h, config) = (self.clone(), s.clone());
        tokio::spawn(async move {
            let r = h.connect_mcp(config).await;
            let _ = tx.send(Some(r.map(Arc::new)));
        });
        state
    }

    /// Connect to a server outside agent sessions.
    async fn connect_mcp(&self, config: McpServerConfig) -> Result<McpClient, String> {
        validate_config(&config)?;
        match config.transport {
            McpTransport::Http => McpClient::connect_remote(config, &self.http).await,
            McpTransport::Stdio => {
                let spec = self.chat_sandbox().await?;
                McpClient::connect(config, &spec, &self.http).await
            }
        }
    }

    /// Connect to a server as it would be saved, for the "Test" button. Returns its tools.
    pub async fn test_mcp(self: &Arc<Self>, config: McpServerConfig) -> Result<Vec<McpTool>, String> {
        let r = self.connect_mcp(config).await;
        // The sandbox it may have started is removed when the chat does not use it.
        tokio::spawn(self.clone().close_idle_connections());
        Ok(r?.tools)
    }

    async fn chat_mcp_call(self: &Arc<Self>, server: &str, tool: &str, args: &Value) -> Result<String, String> {
        for retry in [true, false] {
            let config = {
                let cfg = self.config.read().await;
                cfg.mcp_servers.iter().find(|s| s.name == server && s.enabled).cloned()
            };
            let config = config.ok_or("this MCP server was switched off")?;
            let state = {
                let mut open = self.chat_mcp.connections.lock().await;
                self.connection(&mut open, &config)
            };
            let client = connected(state).await?;
            match client.call_tool(tool, args).await {
                Ok((false, text)) => return Ok(text),
                Ok((true, text)) => return Err(text),
                Err(e) => {
                    // The next call starts a new connection. This one is only repeated when the server
                    // says it does not know the session, since then it did nothing.
                    let mut open = self.chat_mcp.connections.lock().await;
                    if open.get(server).is_some_and(|c| matches!(&*c.state.borrow(), Some(Ok(x)) if Arc::ptr_eq(x, &client))) {
                        open.remove(server);
                    }
                    if !(retry && e.starts_with("MCP server returned 404")) {
                        return Err(e);
                    }
                }
            }
        }
        unreachable!("the second round returns")
    }

    /// Sandbox of the `stdio` servers, running.
    async fn chat_sandbox(&self) -> Result<SandboxSpec, String> {
        let cfg = self.config.read().await.clone();
        let cli = self.container_cli().await;
        let execution = Self::default_execution(&cfg, false, cli.is_ok());
        let network = if execution == ExecutionMode::Host { "host" } else { &cfg.default_network };
        let spec = self.sandbox_spec(&chat_meta(execution, &cfg.default_image, network)).await?;
        let mut current = self.chat_mcp.sandbox.lock().await;
        let fits = current.as_ref().is_some_and(|c| {
            c.is_host() == spec.is_host() && c.image == spec.image && c.network == spec.network
        });
        if !fits {
            // From another image or network, or left behind when the peer ended.
            if let Ok(cli) = &cli {
                let _ = sandbox::remove(cli, &spec.container_name).await;
            }
        }
        sandbox::ensure_running(&spec).await?;
        *current = Some(spec.clone());
        Ok(spec)
    }

    /// Runs while there are connections.
    async fn close_idle_connections(self: Arc<Self>) {
        loop {
            tokio::time::sleep(Duration::from_secs(60)).await;
            let mut open = self.chat_mcp.connections.lock().await;
            open.retain(|_, c| c.used.elapsed() < IDLE);
            if !open.is_empty() {
                continue;
            }
            // Under both locks, so that no server starts in it meanwhile.
            if let Some(spec) = self.chat_mcp.sandbox.lock().await.take() {
                if let sandbox::Backend::Container(cli) = &spec.backend {
                    let _ = sandbox::remove(cli, &spec.container_name).await;
                }
            }
            return;
        }
    }
}

fn chat_meta(execution: ExecutionMode, image: &str, network: &str) -> SessionMeta {
    serde_json::from_value(json!({
        "id": SANDBOX_ID,
        "title": "Chat",
        "model": "",
        "image": image,
        "network": network,
        "mounts": [],
        "workdir": "/workspace",
        "container": container_name_for(SANDBOX_ID),
        "execution": execution,
        "approval_mode": super::config::ApprovalMode::AskWrites,
        "created_at": now_secs(),
        "updated_at": now_secs(),
        "status": SessionStatus::Idle,
    }))
    .expect("a session")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_approval_flag_does_not_need_a_new_connection() {
        let a: McpServerConfig = serde_json::from_value(json!({"name": "a", "transport": "http", "url": "https://x/mcp"})).unwrap();
        assert!(same_connection(&a, &McpServerConfig { trusted: true, ..a.clone() }));
        assert!(!same_connection(&a, &McpServerConfig { url: Some("https://y/mcp".into()), ..a.clone() }));
        assert_eq!(chat_meta(ExecutionMode::Container, "img", "bridge").container, "mtrxai-agent-chatmcp");
    }
}
