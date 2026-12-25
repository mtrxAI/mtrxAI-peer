//! Sealed inference end to end: consumer seals to the cell key the provider advertises, the
//! provider relays the envelope through `forward_chat_stream` without seeing plaintext, and the
//! consumer opens and translates the response. The cell is a wiremock server that speaks the
//! real `mtrxai-sealed-v1` protocol.

use base64::Engine as _;
use futures_util::StreamExt;
use mtrxai_sealed::{CellKeyPair, ResponseHead, SealedRequest};
use peer::client_config::{ClientConfig, LlmServerEntry};
use peer::llm_proxy::ProxyState;
use peer::sealed_cell::{self, SealPolicy, SealedResponseDecoder};
use serde_json::json;
use std::sync::{Arc, Mutex as StdMutex};
use tokio::sync::{mpsc, Mutex, RwLock};
use wiremock::matchers::{method, path, path_regex};
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

mod common;

const SECRET_PROMPT: &str = "il mio segreto aziendale";
const SECRET_ANSWER: &str = "risposta riservata";

struct SealedCell {
    keys: Arc<CellKeyPair>,
    seen_paths: Arc<StdMutex<Vec<String>>>,
}

impl Respond for SealedCell {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        assert!(
            request.headers.get("x-mtrxai-request-id").is_some(),
            "provider must tag sealed requests for usage accounting"
        );
        let sealed: SealedRequest = serde_json::from_slice(&request.body).unwrap();
        let (inner, mut sealer) = self.keys.open_request(&sealed).unwrap();
        self.seen_paths.lock().unwrap().push(inner.path.clone());
        let body = String::from_utf8(inner.body_bytes().unwrap()).unwrap();
        assert!(body.contains(SECRET_PROMPT));
        assert!(
            body.contains("include_usage"),
            "consumer must ask for usage"
        );

        let mut out = Vec::new();
        out.extend(
            sealer
                .head(&ResponseHead {
                    status: 200,
                    content_type: Some("text/event-stream".into()),
                })
                .unwrap(),
        );
        let delta = format!(
            "data: {}\n\n",
            json!({"choices":[{"delta":{"content": SECRET_ANSWER}}]})
        );
        out.extend(sealer.data(delta.as_bytes()).unwrap());
        out.extend(
            sealer
                .data(b"data: {\"choices\":[],\"usage\":{\"prompt_tokens\":7,\"completion_tokens\":3,\"total_tokens\":10}}\n\ndata: [DONE]\n\n")
                .unwrap(),
        );
        out.extend(sealer.finish().unwrap());
        ResponseTemplate::new(200)
            .insert_header("content-type", "application/vnd.mtrxai.sealed-stream")
            .set_body_bytes(out)
    }
}

async fn provider_state(cell: &MockServer) -> ProxyState {
    let (proxy_cmd_tx, _) = mpsc::channel(1);
    let (runtime_event_tx, room_notify_tx, swarm_notify_tx) = common::test_notify_channels();
    let shared_state = Arc::new(Mutex::new(common::test_app_state(proxy_cmd_tx)));
    let config = ClientConfig {
        setup_complete: true,
        llm_servers: vec![LlmServerEntry {
            id: "cell".to_string(),
            kind: "inference-cell".to_string(),
            url: cell.uri(),
            label: None,
            attached: true,
            order: 0,
            source: "test".to_string(),
            api_type: None,
            models: Vec::new(),
            advertise_to_cluster: true,
        }],
        ..Default::default()
    };
    let state = ProxyState::new(
        shared_state,
        Arc::new(RwLock::new(config.clone())),
        "127.0.0.1:8080".to_string(),
        11345,
        "127.0.0.1".to_string(),
        runtime_event_tx,
        room_notify_tx,
        swarm_notify_tx,
        true,
        common::test_tx_store(),
        common::test_peer_stats(),
        common::test_peer_registry(),
        common::test_moderation_channel(),
        &config,
    );
    state
        .llm_registry
        .inner
        .sync_from_config(&config)
        .await
        .unwrap();
    state
}

#[tokio::test]
async fn provider_relays_only_ciphertext_and_consumer_reads_answer() {
    std::env::set_var(
        "MTRXAI_SEALED_PINS_PATH",
        std::env::temp_dir().join(format!("pins-{}.json", uuid::Uuid::new_v4())),
    );
    let keys = Arc::new(CellKeyPair::generate());
    let seen_paths = Arc::new(StdMutex::new(Vec::new()));
    let cell = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/mtrxai/v1/info"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "engine": "llamacpp",
            "inference_api": "openai",
            "e2ee": {
                "protocol": mtrxai_sealed::PROTOCOL,
                "public_key": keys.public_key_b64(),
                "key_id": keys.key_id(),
                "path": mtrxai_icell_api::SEALED_PATH,
            }
        })))
        .mount(&cell)
        .await;
    Mock::given(method("GET"))
        .and(path("/v1/models"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"data": [{"id": "qwen", "object": "model"}]})),
        )
        .mount(&cell)
        .await;
    Mock::given(method("POST"))
        .and(path(mtrxai_icell_api::SEALED_PATH))
        .respond_with(SealedCell {
            keys: keys.clone(),
            seen_paths: seen_paths.clone(),
        })
        .expect(1)
        .mount(&cell)
        .await;
    Mock::given(method("GET"))
        .and(path_regex(r"^/mtrxai/v1/sealed/usage/s[0-9a-f]{32}$"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(
                json!({"prompt_tokens": 7, "completion_tokens": 3, "total_tokens": 10}),
            ),
        )
        .mount(&cell)
        .await;

    let provider = provider_state(&cell).await;

    // Provider advertises its cell key in the catalog.
    let advert = sealed_cell::local_advert(&provider)
        .await
        .expect("provider advertises the cell key");
    assert_eq!(advert.e2ee.public_key, keys.public_key_b64());
    // Cluster path: the provider sends it as JSON in RespondConnectOffer and the lobby relays it
    // unchanged in ConnectUpdate.provider_cell_e2ee.
    let via_lobby: sealed_cell::SealedCellAdvert =
        serde_json::from_value(serde_json::to_value(&advert).unwrap()).unwrap();
    assert_eq!(via_lobby, advert);

    // Consumer seals an Ollama /api/chat request to that key.
    let client_body = json!({
        "model": "qwen",
        "stream": true,
        "messages": [{"role": "user", "content": SECRET_PROMPT}],
    });
    let prepared = sealed_cell::prepare_outbound(
        SealPolicy::Require,
        "provider-1",
        Some(&advert),
        "/api/chat",
        &client_body,
    )
    .unwrap()
    .expect("request is sealed");
    assert!(!prepared.body.to_string().contains(SECRET_PROMPT));

    // Provider path: exactly what swarm/cluster dispatchers call.
    let mut stream = provider
        .forward_chat_stream("/api/chat", &prepared.body, "qwen")
        .await
        .expect("relay accepted");
    let mut relayed = String::new();
    while let Some(chunk) = stream.next().await {
        relayed.push_str(&String::from_utf8(chunk.unwrap().to_vec()).unwrap());
    }
    assert!(
        !relayed.contains(SECRET_ANSWER),
        "provider must not see the answer"
    );
    assert!(!relayed.contains(SECRET_PROMPT));
    let usage = peer::token_usage::parse_usage_from_buffer(&relayed).expect("usage line");
    assert_eq!(usage.total_tokens, 10, "provider can still account tokens");
    assert_eq!(
        seen_paths.lock().unwrap().as_slice(),
        ["/v1/chat/completions"]
    );

    // Consumer opens the relayed stream and gets Ollama NDJSON back.
    let mut decoder = SealedResponseDecoder::new(prepared.opener, prepared.translate_model);
    let mut plain = String::new();
    for line in relayed.lines() {
        for out in decoder.line(line).unwrap() {
            plain.push_str(&out);
        }
    }
    decoder.finish().unwrap();
    let lines: Vec<serde_json::Value> = plain
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(lines[0]["message"]["content"], SECRET_ANSWER);
    let last = lines.last().unwrap();
    assert_eq!(last["done"], true);
    assert_eq!(last["eval_count"], 3);

    // A provider replaying (and tampering with) a response from another session is detected:
    // each request has its own response key.
    let first = relayed.lines().next().unwrap();
    let v: serde_json::Value = serde_json::from_str(first).unwrap();
    let mut raw = base64::engine::general_purpose::STANDARD
        .decode(v["mtrxai_sealed_chunk"].as_str().unwrap())
        .unwrap();
    let last_byte = raw.len() - 1;
    raw[last_byte] ^= 1;
    let tampered =
        json!({"mtrxai_sealed_chunk": base64::engine::general_purpose::STANDARD.encode(raw)})
            .to_string();
    let prepared2 = sealed_cell::prepare_outbound(
        SealPolicy::Auto,
        "provider-1",
        Some(&advert),
        "/api/chat",
        &client_body,
    )
    .unwrap()
    .unwrap();
    let mut decoder2 = SealedResponseDecoder::new(prepared2.opener, prepared2.translate_model);
    assert!(decoder2.line(&tampered).is_err());
}

/// The provider relays a consumer's attestation challenge to its cell unchanged and returns
/// the cell's answer as one line; it never reaches the plaintext chat path.
#[tokio::test]
async fn provider_relays_attestation_challenge_to_the_cell() {
    use wiremock::matchers::body_partial_json;

    let cell = MockServer::start().await;
    let nonce = "ab".repeat(32);
    let answer = json!({
        "key_id": "kid",
        "public_key": "pk",
        "attestation": {"provider": "tpm2", "evidence": "ZXY=", "report_data": "cmQ="},
        "issued_at": 1
    });
    Mock::given(method("GET"))
        .and(path("/v1/models"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"data": [{"id": "qwen", "object": "model"}]})),
        )
        .mount(&cell)
        .await;
    Mock::given(method("POST"))
        .and(path(mtrxai_icell_api::ATTEST_PATH))
        .and(body_partial_json(json!({"nonce": nonce, "key_id": "kid"})))
        .respond_with(ResponseTemplate::new(200).set_body_json(answer.clone()))
        .expect(1)
        .mount(&cell)
        .await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(500))
        .expect(0)
        .mount(&cell)
        .await;

    let state = provider_state(&cell).await;
    let body = json!({
        "model": "qwen",
        "stream": false,
        peer::cell_attest::ATTEST_FIELD: {"nonce": nonce, "key_id": "kid"}
    });
    let mut stream = state
        .forward_chat_stream("/v1/chat/completions", &body, "qwen")
        .await
        .expect("relay");
    let mut raw = Vec::new();
    while let Some(chunk) = stream.next().await {
        raw.extend_from_slice(&chunk.unwrap());
    }
    let got: serde_json::Value = serde_json::from_slice(&raw).unwrap();
    assert_eq!(got, answer);
}
