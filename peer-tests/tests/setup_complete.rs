mod common;

use common::test_app_state;
use http_body_util::BodyExt;
use peer::client_config::{ClientConfig, ClusterMembership, SwarmMembership};
use peer::llm_proxy::ProxyState;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use tokio::sync::{mpsc, Mutex as AsyncMutex, RwLock};
use tower::ServiceExt;
use uuid::Uuid;

fn config_path_lock() -> &'static AsyncMutex<()> {
    static LOCK: OnceLock<AsyncMutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| AsyncMutex::new(()))
}

async fn with_temp_config_path<F, Fut, R>(f: F) -> R
where
    F: FnOnce(PathBuf) -> Fut,
    Fut: std::future::Future<Output = R>,
{
    let _guard = config_path_lock().lock().await;
    let path = std::env::temp_dir().join(format!(
        "mtrxai-setup-complete-test-{}.json",
        Uuid::new_v4()
    ));
    // SAFETY: tests serialize env mutation via config_path_lock.
    unsafe {
        std::env::set_var("MTRXAI_CONFIG_PATH", &path);
    }
    let result = f(path.clone()).await;
    let _ = std::fs::remove_file(&path);
    result
}

fn sample_cluster() -> ClusterMembership {
    ClusterMembership {
        cluster_id: Uuid::new_v4().to_string(),
        name: Some("europe".to_string()),
        visibility: Some("public".to_string()),
        accepting_jobs: None,
        connected: None,
        room_secret: None,
        cluster_password: None,
        require_e2ee: None,
        require_tee: None,
        required_attestation_flags: None,
        schedule_enabled: None,
        schedule_start: None,
        schedule_end: None,
        created_by: None,
    }
}

fn sample_swarm() -> SwarmMembership {
    SwarmMembership {
        swarm_id: Uuid::new_v4().to_string(),
        name: Some("test-swarm".to_string()),
        p2p_token: "test-token".to_string(),
        bootnodes: Vec::new(),
        accepting_jobs: None,
        connected: None,
        require_e2ee: None,
        require_tee: None,
        required_attestation_flags: None,
        schedule_enabled: None,
        schedule_start: None,
        schedule_end: None,
    }
}

fn test_state(cfg: ClientConfig) -> ProxyState {
    let setup_complete = cfg.setup_complete;
    let (proxy_cmd_tx, _) = mpsc::channel(1);
    let (runtime_event_tx, room_notify_tx, swarm_notify_tx) = common::test_notify_channels();
    let shared_state = Arc::new(tokio::sync::Mutex::new(test_app_state(proxy_cmd_tx)));
    let config = Arc::new(RwLock::new(cfg.clone()));
    ProxyState::new(
        shared_state,
        config,
        "127.0.0.1:8080".to_string(),
        11345,
        "127.0.0.1".to_string(),
        runtime_event_tx,
        room_notify_tx,
        swarm_notify_tx,
        setup_complete,
        common::test_tx_store(),
        common::test_peer_stats(),
        common::test_peer_registry(),
        common::test_moderation_channel(),
        &cfg,
    )
}

fn registered_consumer_config(with_cluster: bool, with_swarm: bool) -> ClientConfig {
    ClientConfig {
        peer_id: Some(Uuid::new_v4().to_string()),
        service_id: Some(Uuid::new_v4().to_string()),
        service_name: Some("mobile-consumer".to_string()),
        clusters: if with_cluster {
            vec![sample_cluster()]
        } else {
            Vec::new()
        },
        swarms: if with_swarm {
            vec![sample_swarm()]
        } else {
            Vec::new()
        },
        setup_complete: false,
        llm_servers: Vec::new(),
        ..Default::default()
    }
}

async fn json_body(response: axum::response::Response) -> Value {
    let body = response.into_body().collect().await.unwrap().to_bytes();
    serde_json::from_slice(&body).unwrap()
}

#[tokio::test]
async fn get_setup_reports_step_3_without_local_llm() {
    let state = test_state(registered_consumer_config(true, false));
    let app = peer::api::router(state);
    let response = app
        .oneshot(
            axum::http::Request::builder()
                .uri("/api/client/setup")
                .body(axum::body::Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), axum::http::StatusCode::OK);
    let json = json_body(response).await;
    assert_eq!(json["complete"], false);
    assert_eq!(json["step"], 3);
    assert_eq!(json["has_peer"], true);
    assert_eq!(json["has_clusters"], true);
    assert_eq!(json["has_llm"], false);
}

#[tokio::test]
async fn post_setup_complete_succeeds_without_local_llm() {
    with_temp_config_path(|path| async move {
        let state = test_state(registered_consumer_config(true, false));
        assert!(!state.setup_complete.load(std::sync::atomic::Ordering::Relaxed));

        let app = peer::api::router(state.clone());
        let response = app
            .oneshot(
                axum::http::Request::builder()
                    .method("POST")
                    .uri("/api/client/setup/complete")
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), axum::http::StatusCode::OK);
        let json = json_body(response).await;
        assert_eq!(json["complete"], true);
        assert_eq!(json["step"], 4);
        assert_eq!(json["has_llm"], false);
        assert!(state.setup_complete.load(std::sync::atomic::Ordering::Relaxed));
        assert!(state.client_config.read().await.setup_complete);
        assert!(Path::new(&path).is_file());
    })
    .await;
}

#[tokio::test]
async fn post_setup_complete_succeeds_with_swarm_only() {
    with_temp_config_path(|_path| async move {
        let state = test_state(registered_consumer_config(false, true));
        let app = peer::api::router(state.clone());
        let response = app
            .oneshot(
                axum::http::Request::builder()
                    .method("POST")
                    .uri("/api/client/setup/complete")
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), axum::http::StatusCode::OK);
        let json = json_body(response).await;
        assert_eq!(json["complete"], true);
        assert_eq!(json["has_swarms"], true);
        assert_eq!(json["has_clusters"], false);
        assert_eq!(json["has_llm"], false);
        assert!(state.setup_complete.load(std::sync::atomic::Ordering::Relaxed));
    })
    .await;
}

#[tokio::test]
async fn post_setup_complete_rejects_without_peer() {
    with_temp_config_path(|_path| async move {
        let state = test_state(ClientConfig {
            clusters: vec![sample_cluster()],
            setup_complete: false,
            ..Default::default()
        });
        let app = peer::api::router(state);
        let response = app
            .oneshot(
                axum::http::Request::builder()
                    .method("POST")
                    .uri("/api/client/setup/complete")
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), axum::http::StatusCode::BAD_REQUEST);
        let body = response.into_body().collect().await.unwrap().to_bytes();
        let text = String::from_utf8_lossy(&body);
        assert!(text.contains("Register this peer"), "unexpected body: {text}");
    })
    .await;
}

#[tokio::test]
async fn post_setup_complete_rejects_without_cluster_or_swarm() {
    with_temp_config_path(|_path| async move {
        let state = test_state(ClientConfig {
            peer_id: Some(Uuid::new_v4().to_string()),
            service_id: Some(Uuid::new_v4().to_string()),
            setup_complete: false,
            ..Default::default()
        });
        let app = peer::api::router(state);
        let response = app
            .oneshot(
                axum::http::Request::builder()
                    .method("POST")
                    .uri("/api/client/setup/complete")
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), axum::http::StatusCode::BAD_REQUEST);
        let body = response.into_body().collect().await.unwrap().to_bytes();
        let text = String::from_utf8_lossy(&body);
        assert!(
            text.contains("Join a cluster or swarm"),
            "unexpected body: {text}"
        );
    })
    .await;
}

#[tokio::test]
async fn get_setup_after_complete_reports_finished() {
    with_temp_config_path(|_path| async move {
        let state = test_state(registered_consumer_config(true, false));
        let app = peer::api::router(state);

        let complete = app
            .clone()
            .oneshot(
                axum::http::Request::builder()
                    .method("POST")
                    .uri("/api/client/setup/complete")
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(complete.status(), axum::http::StatusCode::OK);

        let response = app
            .oneshot(
                axum::http::Request::builder()
                    .uri("/api/client/setup")
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), axum::http::StatusCode::OK);
        let json = json_body(response).await;
        assert_eq!(json["complete"], true);
        assert_eq!(json["step"], 4);
        assert_eq!(json["has_llm"], false);
    })
    .await;
}
