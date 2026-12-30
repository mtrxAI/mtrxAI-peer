//! Where inference may run, chosen by the user per kind of data.
//!
//! * **Camera** (detection, OCR, image questions) and **voice** (STT/TTS) can carry personal data
//!   of people who never agreed to anything: by default they stay on this peer and on paired
//!   devices. Private clusters/swarms the user ticked, and cloud services, are two separate
//!   opt-ins. Public clusters are never used for them.
//! * **Text** (every other chat request) keeps using everything unless the user restricts it.
//!
//! There is no silent widening: when the allowed places cannot serve a request it fails with an
//! error naming the setting.
//!
//! The same module covers the provider side: which engines this peer offers, and on which
//! networks. Engines are announced in the ordinary model list as "tasks" (`mtrxai/vision-ocr`, …)
//! so that lobbies and gossip carry them without protocol changes. A task backed by a cloud
//! service is never offered: the caller would not know where the data really goes.

use super::config::{AgentHarnessConfig, SpeechEndpoint};
use crate::client_config::ClientConfig;
use crate::llm_proxy::ProxyState;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// Kind of data of an LLM request on the local API: `camera`, `voice` or `text` (default).
pub const DATA_KIND_HEADER: &str = "x-mtrxai-data-kind";
/// What the calling paired device allows (see [`Ceiling`]).
pub const DATA_CEILING_HEADER: &str = "x-mtrxai-data-ceiling";
/// `details.format` of advertised models that are really served by a cloud API.
const HOSTED_FORMAT: &str = "hosted";

// ------------------------------------------------------------------ configuration

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", content = "id", rename_all = "snake_case")]
pub enum NetworkRef {
    Cluster(String),
    Swarm(String),
}

impl NetworkRef {
    pub fn id(&self) -> &str {
        match self {
            NetworkRef::Cluster(id) | NetworkRef::Swarm(id) => id,
        }
    }

    pub fn kind(&self) -> &'static str {
        match self {
            NetworkRef::Cluster(_) => "cluster",
            NetworkRef::Swarm(_) => "swarm",
        }
    }
}

/// Camera and voice: own devices always; anything else is opt-in.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SensitivePolicy {
    /// Members of the networks in `trusted_networks`.
    pub private_peers: bool,
    pub cloud: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TextPolicy {
    /// Private clusters and swarms.
    pub private_peers: bool,
    pub public_peers: bool,
    pub cloud: bool,
}

impl Default for TextPolicy {
    fn default() -> Self {
        Self {
            private_peers: true,
            public_peers: true,
            cloud: true,
        }
    }
}

/// Engines other peers may use. Paired devices are always served.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SharePolicy {
    pub vision_detect: bool,
    pub vision_ocr: bool,
    pub speech_stt: bool,
    pub speech_tts: bool,
    /// Networks the engines above are offered on (public clusters are ignored).
    pub networks: Vec<NetworkRef>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct InferencePolicy {
    pub camera: SensitivePolicy,
    pub voice: SensitivePolicy,
    pub text: TextPolicy,
    /// Private networks whose members may receive camera or voice data.
    pub trusted_networks: Vec<NetworkRef>,
    pub share: SharePolicy,
}

/// Settings written before this policy existed: keep what the user had explicitly set up (their
/// own cloud speech/vision server, swarm speech peers) and nothing more.
pub fn migrate(cfg: &mut AgentHarnessConfig) {
    let cloud = |url: &str| !url.trim().is_empty() && endpoint_is_cloud(url);
    cfg.inference.voice.cloud = cloud(&cfg.speech.stt.url) || cloud(&cfg.speech.tts.url);
    cfg.inference.camera.cloud = cloud(&cfg.vision.endpoint.url);
    for p in &cfg.speech.remote_peers {
        cfg.inference.voice.private_peers = true;
        let net = NetworkRef::Swarm(p.swarm_id.clone());
        if !cfg.inference.trusted_networks.contains(&net) {
            cfg.inference.trusted_networks.push(net);
        }
    }
}

// ------------------------------------------------------------------ tasks

/// Non-LLM inference that peers can offer each other.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Task {
    Detect,
    Ocr,
    Stt,
    Tts,
}

impl Task {
    pub const ALL: [Task; 4] = [Task::Detect, Task::Ocr, Task::Stt, Task::Tts];

    /// Name in the advertised model list.
    pub fn model(self) -> &'static str {
        match self {
            Task::Detect => "mtrxai/vision-detect",
            Task::Ocr => "mtrxai/vision-ocr",
            Task::Stt => "mtrxai/speech-stt",
            Task::Tts => "mtrxai/speech-tts",
        }
    }

    pub fn path(self) -> &'static str {
        match self {
            Task::Detect => "/api/client/vision/detect",
            Task::Ocr => "/api/client/vision/ocr",
            Task::Stt => "/api/client/speech/transcribe",
            Task::Tts => "/api/client/speech/synthesize",
        }
    }

    pub fn from_model(name: &str) -> Option<Task> {
        Self::ALL.into_iter().find(|t| t.model() == name)
    }

    pub fn from_call(method: &str, path: &str) -> Option<Task> {
        if !method.eq_ignore_ascii_case("POST") {
            return None;
        }
        Self::ALL.into_iter().find(|t| t.path() == path)
    }

    pub fn data(self) -> DataKind {
        match self {
            Task::Detect | Task::Ocr => DataKind::Camera,
            Task::Stt | Task::Tts => DataKind::Voice,
        }
    }
}

pub fn is_task_model(name: &str) -> bool {
    Task::from_model(name).is_some()
}

/// Remove tasks from a network model list and return them.
pub fn split_tasks(models: Vec<Value>) -> (Vec<Value>, Vec<Value>) {
    models
        .into_iter()
        .partition(|m| !m.get("name").and_then(|n| n.as_str()).is_some_and(is_task_model))
}

/// The chat models of a per-network list (see [`split_tasks`]).
pub fn chat_models_of(models: Option<&Vec<Value>>) -> Vec<Value> {
    split_tasks(models.cloned().unwrap_or_default()).0
}

/// Who asked this peer's speech/vision API.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Caller {
    /// This peer's own UI or a local program.
    Local,
    /// A paired device; its request is not forwarded to other paired devices.
    Paired(Option<Ceiling>),
    /// A member of a cluster or swarm: this peer's own engines only.
    Network,
}

impl Caller {
    pub fn from_headers(headers: &axum::http::HeaderMap) -> Self {
        let get = |k: &str| headers.get(k).and_then(|v| v.to_str().ok());
        match get(super::remote::REMOTE_DEVICE_HEADER) {
            None => Caller::Local,
            Some(super::remote::NETWORK_CALLER) => Caller::Network,
            Some(_) => Caller::Paired(get(DATA_CEILING_HEADER).map(Ceiling::decode)),
        }
    }

    /// Where a request from this caller may go.
    pub async fn scope(self, state: &ProxyState, kind: DataKind) -> Scope {
        let ceiling = match self {
            Caller::Local => None,
            Caller::Paired(c) => c,
            Caller::Network => Some(Ceiling {
                private_peers: false,
                cloud: false,
            }),
        };
        scope(state, kind, ceiling).await
    }
}

// ------------------------------------------------------------------ data scope

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DataKind {
    Camera,
    Voice,
    Text,
}

impl DataKind {
    pub fn as_str(self) -> &'static str {
        match self {
            DataKind::Camera => "camera",
            DataKind::Voice => "voice",
            DataKind::Text => "text",
        }
    }

    /// Unknown or missing kinds are plain text requests.
    pub fn parse(s: Option<&str>) -> Self {
        match s {
            Some("camera") => DataKind::Camera,
            Some("voice") => DataKind::Voice,
            _ => DataKind::Text,
        }
    }

    fn subject(self) -> &'static str {
        match self {
            DataKind::Camera => "camera images",
            DataKind::Voice => "voice",
            DataKind::Text => "text",
        }
    }
}

/// Upper bound set by the paired device a request came from. The device that owns the data
/// decides, so the desktop can only be stricter than the phone, never looser.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ceiling {
    pub private_peers: bool,
    pub cloud: bool,
}

impl Ceiling {
    pub fn encode(self) -> String {
        let mut parts = vec!["own"];
        if self.private_peers {
            parts.push("peers");
        }
        if self.cloud {
            parts.push("cloud");
        }
        parts.join(",")
    }

    pub fn decode(s: &str) -> Self {
        let has = |k: &str| s.split(',').any(|p| p.trim() == k);
        Self {
            private_peers: has("peers"),
            cloud: has("cloud"),
        }
    }
}

/// Places one kind of data may go to right now.
#[derive(Debug, Clone)]
pub struct Scope {
    pub kind: DataKind,
    pub private_peers: bool,
    pub public_peers: bool,
    pub cloud: bool,
    trusted: Vec<NetworkRef>,
    /// Private clusters this peer is a member of.
    private_clusters: Vec<String>,
}

impl Scope {
    pub fn new(policy: &InferencePolicy, client: &ClientConfig, kind: DataKind, ceiling: Option<Ceiling>) -> Self {
        let (private_peers, public_peers, cloud) = match kind {
            DataKind::Camera => (policy.camera.private_peers, false, policy.camera.cloud),
            DataKind::Voice => (policy.voice.private_peers, false, policy.voice.cloud),
            DataKind::Text => (policy.text.private_peers, policy.text.public_peers, policy.text.cloud),
        };
        let cap = ceiling.unwrap_or(Ceiling {
            private_peers: true,
            cloud: true,
        });
        Self {
            kind,
            private_peers: private_peers && cap.private_peers,
            public_peers: public_peers && cap.private_peers,
            cloud: cloud && cap.cloud,
            trusted: policy.trusted_networks.clone(),
            private_clusters: private_clusters(client),
        }
    }

    pub fn allows_network(&self, net: &NetworkRef) -> bool {
        let public = !is_private(net, &self.private_clusters);
        match self.kind {
            DataKind::Text if public => self.public_peers,
            DataKind::Text => self.private_peers,
            _ => self.private_peers && !public && self.trusted.contains(net),
        }
    }

    /// Whether a chat model of the picker may be used for this data.
    pub fn allows_model(&self, m: &crate::chat_models::ChatModelEntry) -> bool {
        (self.cloud || !m.cloud) && (m.networks.is_empty() || m.networks.iter().any(|n| self.allows_network(n)))
    }

    /// Networks that may receive this kind of data (camera and voice only).
    pub fn networks(&self) -> Vec<NetworkRef> {
        self.trusted
            .iter()
            .filter(|n| self.allows_network(n))
            .cloned()
            .collect()
    }

    pub fn ceiling(&self) -> Ceiling {
        Ceiling {
            private_peers: self.private_peers,
            cloud: self.cloud,
        }
    }

    pub fn cloud_blocked(&self, what: &str) -> String {
        format!(
            "{what} is a cloud service and {} may not be sent to the cloud (Settings > Where it runs)",
            self.kind.subject()
        )
    }

    pub fn network_blocked(&self, model: &str) -> String {
        format!(
            "{model} runs on other peers and {} may not be sent there (Settings > Where it runs)",
            self.kind.subject()
        )
    }

    /// The entry of `shared_state.network_models` reduced to the networks this data may use.
    pub fn restrict_network_model(&self, model: &Value) -> Result<Value, String> {
        let name = model.get("name").and_then(|n| n.as_str()).unwrap_or("this model");
        if is_hosted(model) && !self.cloud {
            return Err(self.cloud_blocked(name));
        }
        let mut out = model.clone();
        let Some(obj) = out.as_object_mut() else {
            return Err(self.network_blocked(name));
        };
        let mut left = false;
        for (list, id_key, wrap) in [
            (
                "_clusters",
                "cluster_id",
                NetworkRef::Cluster as fn(String) -> NetworkRef,
            ),
            ("_swarms", "swarm_id", NetworkRef::Swarm as fn(String) -> NetworkRef),
        ] {
            if let Some(arr) = obj.get_mut(list).and_then(|v| v.as_array_mut()) {
                arr.retain(|e| {
                    e.get(id_key)
                        .and_then(|v| v.as_str())
                        .is_some_and(|id| self.allows_network(&wrap(id.to_string())))
                });
                left |= !arr.is_empty();
            }
        }
        for (key, wrap) in [
            ("_cluster_id", NetworkRef::Cluster as fn(String) -> NetworkRef),
            ("_room_id", NetworkRef::Cluster as fn(String) -> NetworkRef),
            ("_swarm_id", NetworkRef::Swarm as fn(String) -> NetworkRef),
        ] {
            let Some(id) = obj.get(key).and_then(|v| v.as_str()).map(str::to_string) else {
                continue;
            };
            if self.allows_network(&wrap(id)) {
                left = true;
            } else {
                obj.remove(key);
            }
        }
        if left {
            Ok(out)
        } else {
            Err(self.network_blocked(name))
        }
    }
}

/// Scope for `kind` with the current settings.
pub async fn scope(state: &ProxyState, kind: DataKind, ceiling: Option<Ceiling>) -> Scope {
    let policy = super::harness(state).config.read().await.inference.clone();
    let client = state.client_config.read().await;
    Scope::new(&policy, &client, kind, ceiling)
}

/// Scope of an LLM request received on the local API.
pub async fn scope_for_headers(state: &ProxyState, headers: &axum::http::HeaderMap) -> Scope {
    let get = |k: &str| headers.get(k).and_then(|v| v.to_str().ok());
    let kind = DataKind::parse(get(DATA_KIND_HEADER));
    scope(state, kind, get(DATA_CEILING_HEADER).map(Ceiling::decode)).await
}

fn private_clusters(client: &ClientConfig) -> Vec<String> {
    // Unknown visibility counts as public.
    client
        .clusters
        .iter()
        .filter(|c| c.visibility.as_deref() == Some("private"))
        .map(|c| c.cluster_id.clone())
        .collect()
}

/// Swarms are joined with a secret token and have no directory, so they count as private; whether
/// the token was passed around is something only the user knows, hence `trusted_networks`.
fn is_private(net: &NetworkRef, private_clusters: &[String]) -> bool {
    match net {
        NetworkRef::Cluster(id) => private_clusters.contains(id),
        NetworkRef::Swarm(_) => true,
    }
}

/// Keep only private networks this peer belongs to.
pub fn prune_networks(policy: &mut InferencePolicy, client: &ClientConfig) {
    let private = private_clusters(client);
    let keep = |n: &NetworkRef| match n {
        NetworkRef::Cluster(_) => is_private(n, &private),
        NetworkRef::Swarm(id) => client.swarms.iter().any(|s| &s.swarm_id == id),
    };
    policy.trusted_networks.retain(&keep);
    policy.share.networks.retain(&keep);
}

// ------------------------------------------------------------------ cloud detection

/// `true` unless the URL points to this computer or to the local network. Unparsable URLs count
/// as cloud.
pub fn endpoint_is_cloud(url: &str) -> bool {
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
    fn v4_local(ip: Ipv4Addr) -> bool {
        // 100.64.0.0/10 is what Tailscale and similar private overlays use.
        let shared = ip.octets()[0] == 100 && (ip.octets()[1] & 0xc0) == 64;
        ip.is_loopback() || ip.is_private() || ip.is_link_local() || ip.is_unspecified() || shared
    }
    fn v6_local(ip: Ipv6Addr) -> bool {
        if let Some(v4) = ip.to_ipv4_mapped() {
            return v4_local(v4);
        }
        let first = ip.segments()[0];
        ip.is_loopback() || ip.is_unspecified() || (first & 0xfe00) == 0xfc00 || (first & 0xffc0) == 0xfe80
    }
    let url = url.trim();
    let with_scheme = if url.contains("://") {
        url.to_string()
    } else {
        format!("http://{url}")
    };
    let Some(host) = reqwest::Url::parse(&with_scheme)
        .ok()
        .and_then(|u| u.host_str().map(|h| h.to_ascii_lowercase()))
    else {
        return true;
    };
    let bare = host.trim_start_matches('[').trim_end_matches(']').trim_end_matches('.');
    if let Ok(ip) = bare.parse::<IpAddr>() {
        return !match ip {
            IpAddr::V4(ip) => v4_local(ip),
            IpAddr::V6(ip) => v6_local(ip),
        };
    }
    let local_suffix = [".local", ".localhost", ".lan", ".internal", ".home.arpa"]
        .iter()
        .any(|s| bare.ends_with(s));
    // Single labels (`localhost`, `nas`, a Docker service name) resolve on the local network.
    !(local_suffix || !bare.contains('.'))
}

/// Mark a model this peer serves through a cloud API, so that peers know before using it.
pub fn mark_hosted(model: &mut Value) {
    if !model.get("details").is_some_and(|d| d.is_object()) {
        model["details"] = json!({});
    }
    model["details"]["format"] = json!(HOSTED_FORMAT);
}

pub fn is_hosted(model: &Value) -> bool {
    model.pointer("/details/format").and_then(|f| f.as_str()) == Some(HOSTED_FORMAT)
}

// ------------------------------------------------------------------ provider side

fn own_speech(ep: &SpeechEndpoint) -> bool {
    ep.is_configured() && !endpoint_is_cloud(&ep.url)
}

/// This peer can run the task on its own hardware or network (never through a cloud service).
pub async fn can_serve(state: &ProxyState, cfg: &AgentHarnessConfig, task: Task) -> bool {
    match task {
        Task::Detect | Task::Ocr => super::vision::own_engines(&cfg.vision),
        Task::Stt => super::speech::own_stt(state, &cfg.speech.stt).await.is_some_and(|s| !s.is_cloud()),
        Task::Tts => own_speech(&cfg.speech.tts),
    }
}

/// The owner offers `task` on `net`.
pub fn shares(cfg: &AgentHarnessConfig, client: &ClientConfig, task: Task, net: &NetworkRef) -> bool {
    let share = &cfg.inference.share;
    let on = match task {
        Task::Detect => share.vision_detect,
        Task::Ocr => share.vision_ocr,
        Task::Stt => share.speech_stt,
        Task::Tts => share.speech_tts,
    };
    let listed = on && share.networks.contains(net) && is_private(net, &private_clusters(client));
    // Older switch: voice on every swarm of this peer.
    let legacy = cfg.speech.share_with_swarm && task.data() == DataKind::Voice && matches!(net, NetworkRef::Swarm(_));
    listed || legacy
}

/// Entries to add to the model list advertised on `net`.
pub async fn advertised_tasks(state: &ProxyState, net: &NetworkRef) -> Vec<Value> {
    let cfg = super::harness(state).config.read().await.clone();
    let client = state.client_config.read().await.clone();
    let mut out = Vec::new();
    for t in Task::ALL {
        if shares(&cfg, &client, t, net) && can_serve(state, &cfg, t).await {
            out.push(json!({
                "name": t.model(),
                "details": {"family": "mtrxai-task", "format": "task"},
                "_status": {"loaded": true},
            }));
        }
    }
    out
}

// ------------------------------------------------------------------ consumer side

/// Networks allowed by `scope` where some peer offers `task`, in the user's order.
pub async fn networks_for_task(state: &ProxyState, scope: &Scope, task: Task) -> Vec<NetworkRef> {
    use crate::shared::NetworkMode;
    let mode = state.client_config.read().await.p2p_mode;
    let app = state.shared_state.lock().await;
    let Some(entry) = app
        .network_tasks
        .iter()
        .find(|m| m.get("name").and_then(|n| n.as_str()) == Some(task.model()))
    else {
        return Vec::new();
    };
    let offered = |list: &str, key: &str, id: &str| {
        entry
            .get(list)
            .and_then(|v| v.as_array())
            .is_some_and(|a| a.iter().any(|e| e.get(key).and_then(|v| v.as_str()) == Some(id)))
    };
    scope
        .networks()
        .into_iter()
        .filter(|n| match n {
            NetworkRef::Cluster(id) => mode != NetworkMode::Swarm && offered("_clusters", "cluster_id", id),
            NetworkRef::Swarm(id) => mode != NetworkMode::Cluster && offered("_swarms", "swarm_id", id),
        })
        .collect()
}

/// Display name of a network.
pub async fn network_label(state: &ProxyState, net: &NetworkRef) -> String {
    let client = state.client_config.read().await;
    let name = match net {
        NetworkRef::Cluster(id) => client
            .clusters
            .iter()
            .find(|c| &c.cluster_id == id)
            .and_then(|c| c.name.clone()),
        NetworkRef::Swarm(id) => client
            .swarms
            .iter()
            .find(|s| &s.swarm_id == id)
            .and_then(|s| s.name.clone()),
    };
    name.filter(|n| !n.trim().is_empty())
        .unwrap_or_else(|| net.id().chars().take(8).collect())
}

/// Everything the settings page needs besides the policy itself.
pub async fn overview(state: &ProxyState) -> Value {
    let cfg = super::harness(state).config.read().await.clone();
    let client = state.client_config.read().await.clone();
    let private = private_clusters(&client);
    let clusters = client
        .clusters
        .iter()
        .map(|c| (NetworkRef::Cluster(c.cluster_id.clone()), c.name.clone()));
    let swarms = client
        .swarms
        .iter()
        .map(|s| (NetworkRef::Swarm(s.swarm_id.clone()), s.name.clone()));
    let networks: Vec<Value> = clusters
        .chain(swarms)
        .map(|(n, name)| {
            json!({
                "kind": n.kind(),
                "id": n.id(),
                "name": name.filter(|x| !x.trim().is_empty()).unwrap_or_else(|| n.id().to_string()),
                "private": is_private(&n, &private),
            })
        })
        .collect();
    let offered: Vec<Value> = state
        .shared_state
        .lock()
        .await
        .network_tasks
        .iter()
        .map(|m| json!({"task": m.get("name"), "peers": m.get("_peer_count")}))
        .collect();
    let cloud = |url: &str| !url.trim().is_empty() && endpoint_is_cloud(url);
    let mut servable = serde_json::Map::new();
    for t in Task::ALL {
        servable.insert(t.model().to_string(), json!(can_serve(state, &cfg, t).await));
    }
    json!({
        "networks": networks,
        "offered": offered,
        "can_serve": servable,
        "cloud_endpoints": {
            "stt": cloud(&cfg.speech.stt.url),
            "tts": cloud(&cfg.speech.tts.url),
            "vision": cloud(&cfg.vision.endpoint.url),
        },
        "paired_remotes": cfg.remotes.len(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent_harness::config::SpeechPeer;

    fn client() -> ClientConfig {
        serde_json::from_value(json!({
            "clusters": [
                {"cluster_id": "home", "visibility": "private"},
                {"cluster_id": "world", "visibility": "public"},
                {"cluster_id": "unknown"},
            ],
            "swarms": [{"swarm_id": "s1", "p2p_token": "t"}, {"swarm_id": "s2", "p2p_token": "t"}],
        }))
        .unwrap()
    }

    fn c(id: &str) -> NetworkRef {
        NetworkRef::Cluster(id.into())
    }
    fn s(id: &str) -> NetworkRef {
        NetworkRef::Swarm(id.into())
    }

    #[test]
    fn camera_and_voice_stay_home_by_default() {
        let p = InferencePolicy::default();
        for kind in [DataKind::Camera, DataKind::Voice] {
            let sc = Scope::new(&p, &client(), kind, None);
            assert!(!sc.cloud && sc.networks().is_empty());
            assert!(!sc.allows_network(&c("home")) && !sc.allows_network(&s("s1")));
        }
        let text = Scope::new(&p, &client(), DataKind::Text, None);
        assert!(text.cloud && text.allows_network(&c("world")) && text.allows_network(&s("s1")));
    }

    #[test]
    fn only_ticked_private_networks_get_camera_data() {
        let p = InferencePolicy {
            camera: SensitivePolicy {
                private_peers: true,
                cloud: false,
            },
            trusted_networks: vec![c("home"), c("world"), c("unknown"), s("s1")],
            ..Default::default()
        };
        let sc = Scope::new(&p, &client(), DataKind::Camera, None);
        assert_eq!(
            sc.networks(),
            vec![c("home"), s("s1")],
            "public or unknown clusters never"
        );
        assert!(!sc.allows_network(&s("s2")), "not ticked");
        assert!(Scope::new(&p, &client(), DataKind::Voice, None).networks().is_empty());
        let phone = Some(Ceiling::decode("own"));
        assert!(Scope::new(&p, &client(), DataKind::Camera, phone).networks().is_empty());
    }

    #[test]
    fn pruning_drops_public_and_foreign_networks() {
        let mut p = InferencePolicy {
            trusted_networks: vec![c("home"), c("world"), s("s1"), s("left")],
            ..Default::default()
        };
        p.share.networks = vec![c("unknown"), s("s2")];
        prune_networks(&mut p, &client());
        assert_eq!(p.trusted_networks, vec![c("home"), s("s1")]);
        assert_eq!(p.share.networks, vec![s("s2")]);
    }

    #[test]
    fn ceiling_roundtrip() {
        for (peers, cloud) in [(false, false), (true, false), (false, true), (true, true)] {
            let v = Ceiling {
                private_peers: peers,
                cloud,
            };
            assert_eq!(Ceiling::decode(&v.encode()), v);
        }
        assert_eq!(Ceiling::decode("garbage"), Ceiling::decode("own"));
    }

    #[test]
    fn network_models_are_restricted() {
        let p = InferencePolicy {
            camera: SensitivePolicy {
                private_peers: true,
                cloud: false,
            },
            trusted_networks: vec![c("home")],
            ..Default::default()
        };
        let sc = Scope::new(&p, &client(), DataKind::Camera, None);
        let mut m = json!({
            "name": "gemma3",
            "_cluster_id": "world",
            "_clusters": [{"cluster_id": "world", "peer_count": 9}, {"cluster_id": "home", "peer_count": 1}],
            "_swarm_id": "s1",
            "_swarms": [{"swarm_id": "s1"}],
        });
        let r = sc.restrict_network_model(&m).unwrap();
        assert!(r.get("_cluster_id").is_none() && r.get("_swarm_id").is_none());
        assert_eq!(r["_clusters"], json!([{"cluster_id": "home", "peer_count": 1}]));
        assert_eq!(r["_swarms"], json!([]));
        mark_hosted(&mut m);
        assert!(sc.restrict_network_model(&m).unwrap_err().contains("cloud"));
        let only_public = json!({"name": "x", "_cluster_id": "world", "_clusters": [{"cluster_id": "world"}]});
        assert!(sc.restrict_network_model(&only_public).is_err());
    }

    #[test]
    fn cloud_urls() {
        for local in [
            "http://127.0.0.1:8000",
            "localhost:8000",
            "http://192.168.1.4/v1",
            "http://10.0.0.2",
            "http://172.20.0.3:1",
            "http://100.101.5.6",
            "http://[::1]:80",
            "http://[fd00::1]",
            "http://nas:9000",
            "http://studio.local",
        ] {
            assert!(!endpoint_is_cloud(local), "{local}");
        }
        for cloud in [
            "https://api.openai.com/v1",
            "http://8.8.8.8",
            "http://100.1.2.3",
            "http://172.32.0.1",
            "https://local.example.com",
            "http://127.0.0.1.example.com",
            "http://localhost@evil.example",
            "",
        ] {
            assert!(endpoint_is_cloud(cloud), "{cloud}");
        }
    }

    #[test]
    fn sharing_needs_task_network_and_own_engine() {
        let mut cfg = AgentHarnessConfig::default();
        cfg.speech.stt.url = "http://127.0.0.1:8000".into();
        cfg.speech.tts.url = "https://api.openai.com".into();
        assert!(!shares(&cfg, &client(), Task::Stt, &c("home")), "off by default");
        cfg.inference.share.speech_stt = true;
        cfg.inference.share.networks = vec![c("home"), c("world")];
        assert!(shares(&cfg, &client(), Task::Stt, &c("home")));
        assert!(!shares(&cfg, &client(), Task::Stt, &c("world")), "public cluster");
        assert!(!shares(&cfg, &client(), Task::Tts, &c("home")));
        assert!(own_speech(&cfg.speech.stt));
        assert!(!own_speech(&cfg.speech.tts), "cloud-backed engines are not offered");
        cfg.speech.share_with_swarm = true;
        assert!(shares(&cfg, &client(), Task::Tts, &s("s1")) && !shares(&cfg, &client(), Task::Detect, &s("s1")));
    }

    #[test]
    fn migration_keeps_explicit_choices_only() {
        let mut cfg = AgentHarnessConfig::default();
        migrate(&mut cfg);
        assert_eq!(cfg.inference, InferencePolicy::default());
        cfg.speech.stt.url = "https://api.openai.com/v1".into();
        cfg.speech.remote_peers.push(SpeechPeer {
            peer_id: "p".into(),
            swarm_id: "s1".into(),
        });
        migrate(&mut cfg);
        assert!(cfg.inference.voice.cloud && cfg.inference.voice.private_peers);
        assert_eq!(cfg.inference.trusted_networks, vec![s("s1")]);
        assert_eq!(cfg.inference.camera, SensitivePolicy::default());
    }

    #[test]
    fn tasks_are_recognized() {
        for t in Task::ALL {
            assert_eq!(Task::from_model(t.model()), Some(t));
            assert_eq!(Task::from_call("post", t.path()), Some(t));
        }
        assert_eq!(Task::from_call("GET", Task::Stt.path()), None);
        assert_eq!(Task::from_call("POST", "/api/client/vision/analyze"), None);
        let (models, tasks) = split_tasks(vec![json!({"name": "llama3"}), json!({"name": "mtrxai/vision-ocr"})]);
        assert_eq!((models.len(), tasks.len()), (1, 1));
    }
}
