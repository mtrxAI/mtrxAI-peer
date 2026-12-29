//! The peer registers its icell's TPM at the lobby: a stand-in icell answers from a software
//! TPM (`swtpm`), a stand-in lobby checks a certificate from a test CA with the code the real
//! lobby uses. Skipped without swtpm.

use mtrxai_tpm::ek::{activate, identity, Credential, TpmIdentity};
use mtrxai_tpm::ek_verify::{make_credential, verify_certificate, TrustStore};
use mtrxai_tpm::enroll::*;
use mtrxai_tpm::StreamTransport;
use peer::client_config::{ClientConfig, LlmServerEntry};
use peer::genuine_tpm::register;
use peer::llm_proxy::ProxyState;
use serde_json::json;
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex as StdMutex};
use tokio::sync::{mpsc, Mutex, RwLock};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

mod common;

struct Swtpm {
    child: Child,
    port: u16,
    dir: PathBuf,
}

impl Drop for Swtpm {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

impl Swtpm {
    fn start() -> Option<Self> {
        if Command::new("swtpm").arg("--version").output().is_err() {
            assert!(
                std::env::var("MTRXAI_REQUIRE_SWTPM").is_err(),
                "swtpm required but not installed"
            );
            return None;
        }
        let dir = std::env::temp_dir().join(format!("peer-tpm-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let child = Command::new("swtpm")
            .args([
                "socket",
                "--tpm2",
                "--flags",
                "not-need-init,startup-clear",
            ])
            .args([
                "--server",
                &format!("type=tcp,port={port},bindaddr=127.0.0.1"),
            ])
            .args([
                "--ctrl",
                &format!("type=tcp,port={},bindaddr=127.0.0.1", port + 1),
            ])
            .args(["--tpmstate", &format!("dir={}", dir.display())])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        Some(Self { child, port, dir })
    }

    fn with<T>(&self, f: impl FnOnce(&mut StreamTransport<TcpStream>) -> T) -> T {
        for _ in 0..200 {
            if let Ok(s) = TcpStream::connect(("127.0.0.1", self.port)) {
                return f(&mut StreamTransport(s));
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        panic!("swtpm did not start");
    }
}

fn openssl(dir: &Path, args: &str) {
    let out = Command::new("openssl")
        .current_dir(dir)
        .args(args.split_whitespace())
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn unhex(s: &str) -> Vec<u8> {
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
        .collect()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Certificate for the TPM's P-256 key, and the CA that issued it.
fn certify(dir: &Path, id: &TpmIdentity) -> (Vec<u8>, TrustStore) {
    let mut spki = unhex("3059301306072a8648ce3d020106082a8648ce3d03010703420004");
    spki.extend(unhex(&id.eks[0].key));
    std::fs::write(dir.join("ek.der"), spki).unwrap();
    openssl(dir, "pkey -pubin -inform DER -in ek.der -out ek.pem");
    openssl(dir, "req -x509 -newkey rsa:2048 -nodes -keyout ca.key -out ca.pem -subj /CN=TestTPM -days 2");
    openssl(dir, "req -new -key ca.key -subj /CN=ek -out ek.csr");
    openssl(dir, "x509 -req -in ek.csr -force_pubkey ek.pem -CA ca.pem -CAkey ca.key -set_serial 1 -days 1 -outform DER -out cert.der");
    let root = std::fs::read_to_string(dir.join("ca.pem")).unwrap();
    (
        std::fs::read(dir.join("cert.der")).unwrap(),
        TrustStore::from_pem(&root, "").unwrap(),
    )
}

const ME: &str = "11111111-1111-4111-8111-111111111111";

async fn peer_with(cell: &MockServer, lobby: &MockServer) -> ProxyState {
    let (proxy_cmd_tx, _) = mpsc::channel(1);
    let (runtime_event_tx, cluster_tx, swarm_tx) = common::test_notify_channels();
    let config = ClientConfig {
        setup_complete: true,
        peer_id: Some(ME.into()),
        llm_servers: vec![LlmServerEntry {
            id: "cell".into(),
            kind: "inference-cell".into(),
            url: cell.uri(),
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
        Arc::new(Mutex::new(common::test_app_state(proxy_cmd_tx))),
        Arc::new(RwLock::new(config.clone())),
        lobby.uri().trim_start_matches("http://").to_string(),
        11345,
        "127.0.0.1".into(),
        runtime_event_tx,
        cluster_tx,
        swarm_tx,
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

#[tokio::test(flavor = "multi_thread")]
async fn a_certified_tpm_is_registered_once() {
    let Some(tpm) = Swtpm::start() else { return };
    let tpm = Arc::new(tpm);
    let mut id = tpm.with(|t| identity(t).unwrap());
    let ak = ak_fingerprint(&id.ak_x, &id.ak_y).unwrap();
    let (certificate, store) = certify(&tpm.dir, &id);

    let cell = MockServer::start().await;
    let lobby = MockServer::start().await;
    let state = peer_with(&cell, &lobby).await;

    // An icell without a TPM, or older than this check.
    assert_eq!(register(&state).await, Ok(None));

    // The lobby: nothing known at first, then what the proof shows.
    let known: Arc<StdMutex<Vec<GenuineTpm>>> = Arc::default();
    let list = known.clone();
    Mock::given(method("GET"))
        .and(path(GENUINE_TPMS_PATH))
        .respond_with(move |_: &Request| {
            ResponseTemplate::new(200).set_body_json(GenuineTpmsResponse {
                tpms: list.lock().unwrap().clone(),
            })
        })
        .mount(&lobby)
        .await;

    // A TPM whose certificate is nowhere to be found.
    let plain = Mock::given(method("POST"))
        .and(path(CELL_IDENTITY_PATH))
        .respond_with(ResponseTemplate::new(200).set_body_json(&id))
        .mount_as_scoped(&cell)
        .await;
    let why = register(&state).await.unwrap_err();
    assert!(why.contains("no manufacturer certificate"), "{why}");
    drop(plain);

    id.certificate = Some(hex(&certificate));
    Mock::given(method("POST"))
        .and(path(CELL_IDENTITY_PATH))
        .respond_with(ResponseTemplate::new(200).set_body_json(&id))
        .mount(&cell)
        .await;
    let hardware = tpm.clone();
    Mock::given(method("POST"))
        .and(path(CELL_ACTIVATE_PATH))
        .respond_with(move |r: &Request| {
            let credential: Credential = serde_json::from_slice(&r.body).unwrap();
            let secret = hex(&hardware.with(|t| activate(t, &credential).unwrap()));
            ResponseTemplate::new(200).set_body_json(json!({ "secret": secret }))
        })
        .mount(&cell)
        .await;
    let secret = [7u8; 32];
    Mock::given(method("POST"))
        .and(path(LOBBY_CHALLENGE_PATH))
        .respond_with(move |r: &Request| {
            let req: TpmChallengeRequest = serde_json::from_slice(&r.body).unwrap();
            assert_eq!(req.peer_id, ME);
            assert!(!req.signature.is_empty());
            let now = chrono::Utc::now().timestamp();
            let ek = verify_certificate(&unhex(&req.certificate), &[], &store, now).unwrap();
            ResponseTemplate::new(200).set_body_json(TpmChallengeResponse {
                challenge_id: "c1".into(),
                credential: make_credential(&ek, &req.ak_x, &req.ak_y, &secret).unwrap(),
            })
        })
        .expect(1)
        .mount(&lobby)
        .await;
    let (list, fingerprint) = (known.clone(), ak.clone());
    Mock::given(method("POST"))
        .and(path(LOBBY_PROOF_PATH))
        .respond_with(move |r: &Request| {
            let proof: TpmProof = serde_json::from_slice(&r.body).unwrap();
            assert_eq!(
                (proof.challenge_id.as_str(), proof.secret),
                ("c1", hex(&secret))
            );
            let tpm = GenuineTpm {
                ak_fingerprint: fingerprint.clone(),
                manufacturer: "TestTPM".into(),
            };
            list.lock().unwrap().push(tpm.clone());
            ResponseTemplate::new(200).set_body_json(tpm)
        })
        .expect(1)
        .mount(&lobby)
        .await;

    for _ in 0..2 {
        let tpm = register(&state).await.unwrap().unwrap();
        assert_eq!(tpm.ak_fingerprint, ak);
    }

    // The consumer's side: this TPM is accepted, one the lobby does not know is not.
    peer::cell_attest::install_reporter(Arc::new(state));
    assert_eq!(peer::genuine_tpm::require_genuine(&ak).await, Ok(()));
    let why = peer::genuine_tpm::require_genuine(&"0".repeat(64))
        .await
        .unwrap_err();
    assert!(why.contains("not registered as genuine"), "{why}");
}
