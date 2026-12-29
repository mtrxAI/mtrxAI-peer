//! Internet search in the Chat page: the tool loop against mock LLM servers and a mock of Exa's
//! MCP server.

use http_body_util::BodyExt;
use peer::client_config::{ClientConfig, LlmServerEntry};
use peer::llm_proxy::ProxyState;
use serde_json::{json, Value};
use std::sync::Arc;
use tokio::sync::{mpsc, Mutex, RwLock};
use tower::ServiceExt;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

mod common;

const FOUND: &str = "Title: Rome weather\nURL: https://weather.example/rome\nPublished: N/A\nAuthor: N/A\nHighlights:\nSunny, 14 degrees.";

async fn state(kind: &str, llm: &MockServer, exa: &MockServer, enabled: bool) -> ProxyState {
    let (cmd, _) = mpsc::channel(1);
    let (events, rooms, swarms) = common::test_notify_channels();
    let config = ClientConfig {
        setup_complete: true,
        web_search_enabled: enabled,
        web_search_url: Some(format!("{}/mcp", exa.uri())),
        llm_servers: vec![LlmServerEntry {
            id: "s1".into(),
            kind: kind.into(),
            url: llm.uri(),
            label: None,
            attached: true,
            order: 0,
            source: "test".into(),
            api_type: None,
            models: Vec::new(),
            advertise_to_cluster: true,
        }],
        ..Default::default()
    };
    let state = ProxyState::new(
        Arc::new(Mutex::new(common::test_app_state(cmd))),
        Arc::new(RwLock::new(config.clone())),
        "127.0.0.1:8080".into(),
        11345,
        "127.0.0.1".into(),
        events,
        rooms,
        swarms,
        true,
        common::test_tx_store(),
        common::test_peer_stats(),
        common::test_peer_registry(),
        common::test_moderation_channel(),
        &config,
    );
    state.llm_registry.inner.sync_from_config(&config).await.unwrap();
    state.llm_registry.inner.rebuild_catalog(peer::ollama_client::gpu_probe_mode()).await.unwrap();
    state
}

async fn exa(answer: ResponseTemplate) -> MockServer {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/mcp"))
        .respond_with(move |r: &Request| {
            let msg: Value = r.body_json().unwrap();
            match msg["method"].as_str().unwrap() {
                "initialize" => ResponseTemplate::new(200)
                    .insert_header("Mcp-Session-Id", "abc")
                    .set_body_json(json!({"jsonrpc": "2.0", "id": msg["id"], "result": {"protocolVersion": "2025-06-18"}})),
                "tools/call" => answer.clone(),
                _ => ResponseTemplate::new(202),
            }
        })
        .mount(&server)
        .await;
    server
}

/// `id` 2 is the call: the handshake is 1.
fn exa_found() -> ResponseTemplate {
    let msg = json!({"jsonrpc": "2.0", "id": 2, "result": {"content": [{"type": "text", "text": FOUND}]}});
    ResponseTemplate::new(200).set_body_raw(format!("event: message\ndata: {msg}\n\n"), "text/event-stream")
}

fn ndjson(lines: &[Value]) -> ResponseTemplate {
    let body: String = lines.iter().map(|l| format!("{l}\n")).collect();
    ResponseTemplate::new(200).set_body_raw(body, "application/x-ndjson")
}

fn ollama_text(text: &str) -> ResponseTemplate {
    ndjson(&[
        json!({"message": {"role": "assistant", "content": text}, "done": false}),
        json!({"message": {"role": "assistant", "content": ""}, "done": true, "eval_count": 3}),
    ])
}

fn ollama_call() -> ResponseTemplate {
    ndjson(&[
        json!({"message": {"role": "assistant", "content": "", "tool_calls": [{"function": {"name": "web_search", "arguments": {"query": "weather in Rome"}}}]}, "done": false}),
        json!({"message": {"role": "assistant", "content": ""}, "done": true}),
    ])
}

/// An Ollama server whose chat answers come from `reply`.
async fn ollama(reply: impl Fn(&Value) -> ResponseTemplate + Send + Sync + 'static) -> MockServer {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/tags"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"models": [{"name": "m", "model": "m"}]})))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/chat"))
        .respond_with(move |r: &Request| reply(&r.body_json().unwrap()))
        .mount(&server)
        .await;
    server
}

async fn ask(state: ProxyState, web_search: bool) -> (u16, Vec<Value>) {
    let mut body = json!({"model": "m", "stream": true, "messages": [{"role": "user", "content": "Weather in Rome?"}]});
    if web_search {
        body["web_search"] = json!(true);
    }
    let req = axum::http::Request::post("/api/client/chat").body(axum::body::Body::from(body.to_string())).unwrap();
    let res = peer::api::router(state).oneshot(req).await.unwrap();
    let status = res.status().as_u16();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    let lines = String::from_utf8_lossy(&bytes).lines().filter_map(|l| serde_json::from_str(l).ok()).collect();
    (status, lines)
}

fn text_of(lines: &[Value]) -> String {
    lines.iter().filter_map(|l| l["message"]["content"].as_str()).collect()
}

fn events(lines: &[Value]) -> Vec<&Value> {
    lines.iter().filter_map(|l| l.get("web_search")).collect()
}

async fn chats(server: &MockServer, at: &str) -> Vec<Value> {
    let all = server.received_requests().await.unwrap();
    all.iter().filter(|r| r.url.path() == at).map(|r| r.body_json().unwrap()).collect()
}

fn last_is_tool(body: &Value) -> bool {
    body["messages"].as_array().unwrap().last().unwrap()["role"] == "tool"
}

#[tokio::test]
async fn ollama_model_searches_then_answers() {
    let llm = ollama(|b| if last_is_tool(b) { ollama_text("Sunny.") } else { ollama_call() }).await;
    let exa = exa(exa_found()).await;
    let (status, lines) = ask(state("ollama", &llm, &exa, true).await, true).await;
    assert_eq!(status, 200);
    assert_eq!(text_of(&lines), "Sunny.");
    let ev = events(&lines);
    assert_eq!(ev[0], &json!({"id": 0, "state": "searching", "query": "weather in Rome"}));
    assert_eq!(ev[1]["sources"], json!([{"title": "Rome weather", "url": "https://weather.example/rome"}]));
    assert_eq!(lines.iter().filter(|l| l["done"] == true).count(), 1);

    let sent = chats(&llm, "/api/chat").await;
    assert_eq!(sent.len(), 2);
    assert!(sent[0].get("web_search").is_none());
    assert_eq!(sent[0]["tools"][0]["function"]["name"], "web_search");
    assert_eq!(sent[0]["messages"][0]["role"], "system");
    let tool = sent[1]["messages"].as_array().unwrap().last().unwrap().clone();
    assert!(tool["content"].as_str().unwrap().contains("14 degrees"));

    // Exa gets the search words and nothing of the conversation, and no key.
    let calls = exa.received_requests().await.unwrap();
    let call = calls.last().unwrap();
    assert_eq!(call.body_json::<Value>().unwrap()["params"]["arguments"], json!({"query": "weather in Rome", "numResults": 5}));
    assert!(call.headers.get("x-api-key").is_none());
    assert_eq!(call.headers.get("mcp-session-id").unwrap(), "abc");
}

#[tokio::test]
async fn openai_compatible_server_gets_matching_call_ids() {
    let llm = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v1/models"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"object": "list", "data": [{"id": "m", "object": "model"}]})))
        .mount(&llm)
        .await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(|r: &Request| {
            let delta = if last_is_tool(&r.body_json().unwrap()) {
                json!({"content": "Sunny."})
            } else {
                json!({"tool_calls": [{"index": 0, "id": "z", "function": {"name": "web_search", "arguments": "{\"query\":\"weather\"}"}}]})
            };
            let chunk = json!({"choices": [{"index": 0, "delta": delta}]});
            ResponseTemplate::new(200).set_body_raw(format!("data: {chunk}\n\ndata: [DONE]\n\n"), "text/event-stream")
        })
        .mount(&llm)
        .await;
    let exa = exa(exa_found()).await;
    let (_, lines) = ask(state("vllm", &llm, &exa, true).await, true).await;
    assert_eq!(text_of(&lines), "Sunny.");
    let sent = chats(&llm, "/v1/chat/completions").await;
    let msgs = sent[1]["messages"].as_array().unwrap();
    let (call, tool) = (&msgs[msgs.len() - 2]["tool_calls"][0], &msgs[msgs.len() - 1]);
    assert_eq!(call["id"], tool["tool_call_id"]);
    assert_eq!(call["function"]["arguments"], "{\"query\":\"weather\"}");
}

#[tokio::test]
async fn switched_off_or_not_asked_means_no_tool_and_no_search() {
    for (enabled, asked) in [(false, true), (true, false)] {
        let llm = ollama(|_| ollama_text("Hi.")).await;
        let exa = exa(exa_found()).await;
        let (_, lines) = ask(state("ollama", &llm, &exa, enabled).await, asked).await;
        assert_eq!(text_of(&lines), "Hi.");
        assert!(events(&lines).is_empty());
        let sent = chats(&llm, "/api/chat").await;
        assert!(sent[0].get("tools").is_none() && sent[0].get("web_search").is_none());
        assert_eq!(sent[0]["messages"].as_array().unwrap().len(), 1);
        assert!(exa.received_requests().await.unwrap().is_empty());
    }
}

#[tokio::test]
async fn model_without_tools_still_answers() {
    let llm = ollama(|b| {
        if b.get("tools").is_some() {
            ResponseTemplate::new(400).set_body_json(json!({"error": "m does not support tools"}))
        } else {
            ollama_text("Hi.")
        }
    })
    .await;
    let exa = exa(exa_found()).await;
    let (status, lines) = ask(state("ollama", &llm, &exa, true).await, true).await;
    assert_eq!((status, text_of(&lines).as_str()), (200, "Hi."));
    assert_eq!(events(&lines), [&json!({"state": "unsupported"})]);
}

#[tokio::test]
async fn failed_search_is_reported_and_the_model_goes_on() {
    let llm = ollama(|b| if last_is_tool(b) { ollama_text("I could not check.") } else { ollama_call() }).await;
    let exa = exa(ResponseTemplate::new(429)).await;
    let (_, lines) = ask(state("ollama", &llm, &exa, true).await, true).await;
    assert_eq!(text_of(&lines), "I could not check.");
    assert_eq!(events(&lines)[1]["state"], "failed");
    assert!(events(&lines)[1]["error"].as_str().unwrap().contains("free daily limit"));
}

#[tokio::test]
async fn searching_forever_is_stopped() {
    let llm = ollama(|b| if b.get("tools").is_some() { ollama_call() } else { ollama_text("Done.") }).await;
    let exa = exa(exa_found()).await;
    let (_, lines) = ask(state("ollama", &llm, &exa, true).await, true).await;
    assert_eq!(text_of(&lines), "Done.");
    assert_eq!(chats(&llm, "/api/chat").await.len(), 4);
}

#[tokio::test]
async fn own_key_is_sent_to_exa() {
    let llm = ollama(|b| if last_is_tool(b) { ollama_text("ok") } else { ollama_call() }).await;
    let exa = exa(exa_found()).await;
    let state = state("ollama", &llm, &exa, true).await;
    state.tx_store.put_server_api_key(peer::web_search::KEY_ID, "k1", None, None).await.unwrap();
    ask(state, true).await;
    let calls = exa.received_requests().await.unwrap();
    assert_eq!(calls.last().unwrap().headers.get("x-api-key").unwrap(), "k1");
}
