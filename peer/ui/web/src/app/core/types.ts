// Shapes returned by the peer's /api/client/* endpoints (see peer/src/api, peer/src/shared.rs).
import type { ChatAttachment } from './files';
// Unknown or optional fields are typed loosely on purpose: the UI must tolerate older peers.

export type NetworkMode = 'cluster' | 'swarm' | 'both';

export interface SetupState {
  complete: boolean;
  step: number;
  has_peer: boolean;
  has_clusters: boolean;
  has_swarms: boolean;
  p2p_mode: NetworkMode;
  has_llm: boolean;
}

export interface LobbyConfig { peer_registration: 'open' | 'invitation' | 'invite_only' | 'register' | string; }

/** The service that created a cluster. */
export interface ClusterCreator { service_id: string; service_name: string; }

export interface PublicCluster {
  cluster_id?: string;
  name: string;
  visibility?: string;
  required_attestation_flags?: number;
  created_by?: ClusterCreator;
}

export interface ClusterMembership {
  cluster_id: string;
  name?: string | null;
  required_attestation_flags?: number;
}

/** A model entry as advertised by an LLM server or the network (free-form JSON). */
export interface ModelEntry {
  name: string;
  model?: string;
  digest?: string;
  modified_at?: string;
  description?: string;
  size?: number;
  details?: {
    parameter_size?: string; quantization_level?: string; family?: string; families?: string[];
    display_name?: string; parent_model?: string;
  };
  _status?: { loaded?: boolean; processor?: string; cpu_pct?: number; gpu_pct?: number; size_vram?: number; size?: number; expires_at?: string; vision?: boolean };
  /** Set by servers that flag models accepting images (icell). */
  vision?: boolean;
  _show_info?: { capabilities?: string[] };
  _source_kind?: string;
  _source_server?: string;
  _source_url?: string;
  _peer_count?: number;
  _loaded_count?: number;
  _network_scope?: string;
  _clusters?: { cluster_id: string; peer_count?: number; loaded_count?: number }[];
  _swarms?: { swarm_id: string; peer_count?: number; loaded_count?: number }[];
  _peers?: { gpu_host?: GpuHost }[];
  [key: string]: unknown;
}

export interface ClusterStatus {
  cluster_id: string;
  name?: string | null;
  visibility?: string | null;
  lobby_connected: boolean;
  outbound_peers: number;
  inbound_peers: number;
  accepting_jobs: boolean;
  connected: boolean;
  network_models: ModelEntry[];
  schedule_enabled: boolean;
  schedule_start?: string;
  schedule_end?: string;
  schedule_inside_window: boolean;
  thermal_paused: boolean;
  last_error?: string;
  required_attestation_flags?: number;
  created_by?: ClusterCreator;
  /** Created by this peer's service, which may change its rules. */
  owned?: boolean;
}

export interface SwarmStatus {
  swarm_id: string;
  name?: string | null;
  p2p_connected: boolean;
  outbound_peers: number;
  inbound_peers: number;
  accepting_jobs: boolean;
  connected: boolean;
  network_models: ModelEntry[];
  schedule_enabled: boolean;
  schedule_start?: string;
  schedule_end?: string;
  schedule_inside_window: boolean;
  thermal_paused: boolean;
  required_attestation_flags?: number;
}

export interface LlmServer {
  id: string;
  kind: string;
  url: string;
  label?: string | null;
  attached: boolean;
  connected: boolean;
  order: number;
  source: string;
  model_count: number;
  has_api_key: boolean;
  has_admin_token: boolean;
  api_type?: string;
  advertise_to_cluster: boolean;
  inference_engine?: string;
  catalog_source?: string;
}

export interface ScannedServer { kind: string; url: string; model_count: number; latency_ms: number; }

export interface GpuDevice { index: number; name: string; temperature_c?: number | null; utilization_pct?: number; memory_used_mb: number; memory_total_mb: number; }

export interface GpuHost {
  available: boolean;
  name?: string;
  producer?: string;
  architecture?: string;
  driver_version?: string;
  cuda_version?: string;
  device_count?: number;
  source?: string;
  temperature_c?: number | null;
  power_draw_w?: number | null;
  memory_utilization_pct?: number;
  utilization_pct?: number;
  memory_used_mb?: number;
  memory_free_mb?: number;
  memory_total_mb?: number;
  devices?: GpuDevice[];
  sampled_at_unix?: number;
}

export interface GpuSample { ts_unix: number; utilization_pct: number; memory_used_mb: number; memory_utilization_pct?: number; temperature_c?: number; power_draw_w?: number; }

export interface PeerTrafficStats {
  tokens_per_sec: number;
  requests_per_min: number;
  session_tokens: number;
  lifetime_tokens: number;
  total_requests: number;
  active_requests: number;
  error_count: number;
  bytes_sent: number;
  bytes_received: number;
  avg_duration_ms: number;
  last_model?: string;
  token_mismatch_count: number;
  warnings: string[];
}

export interface PeerConnection {
  peer_id: string;
  cluster_id?: string;
  swarm_id?: string;
  direction: 'inbound' | 'outbound' | string;
  since_secs: number;
  data_channel_open: boolean;
  blocked: boolean;
  attestation_flags: number;
  stats?: PeerTrafficStats;
}

export interface ModelStartRequest { req_id: string; model: string; cluster_id?: string; swarm_id?: string; status: string; progress_pct?: number; provider_peer?: string; peers?: string[]; message?: string; updated_at_unix: number; }
export interface ModelStartOffer { req_id: string; model: string; cluster_id?: string; swarm_id?: string; requested_by: string; estimated_vram_mb: number; disk_size_mb?: number; run_on_requester?: boolean; received_at_unix: number; }
export interface ConnectionOffer { req_id: string; model: string; cluster_id?: string; requested_by: string; received_at_unix: number; }
export interface LocalModelRun { job_id: string; model: string; status: string; progress_pct?: number; message?: string; updated_at_unix: number; }

export interface PeerStatus {
  peer_id: string;
  service_id: string;
  service_name: string;
  lobby_host: string;
  lobby_api_url: string;
  proxy_port: number;
  proxy_bind: string;
  client_url: string;
  clusters: ClusterStatus[];
  swarms: SwarmStatus[];
  p2p_mode: NetworkMode;
  credit_balance: number;
  lobby_connected: boolean;
  setup_complete: boolean;
  llm_servers: LlmServer[];
  attached_server_count: number;
  /** Whether the lobby knows the TPM of this computer's icell as genuine. */
  cell_tpm?: { genuine: boolean; detail: string };
  local_model_collisions: { name: string; skipped_server: string }[];
  local_models: ModelEntry[];
  network_models: ModelEntry[];
  hidden_models: string[];
  gpu_host?: GpuHost | null;
  gpu_history: { short: GpuSample[]; long: GpuSample[] };
  connections: { outbound_count: number; inbound_count: number; peers: PeerConnection[] };
  model_start_requests: ModelStartRequest[];
  incoming_model_offers: ModelStartOffer[];
  incoming_connection_offers: ConnectionOffer[];
  local_model_runs: LocalModelRun[];
  auto_approve_run_model_request: boolean;
  auto_approve_inference_connections: boolean;
  allow_unattested_peers: boolean;
  ollama_tls_insecure: boolean;
  default_num_predict?: number | null;
  default_num_ctx?: number | null;
  network_paused: boolean;
  network_disconnected: boolean;
  gpu_thermal_guard: { active: boolean; triggered_at?: number; peak_temp_c?: number; threshold_c: number; caused_pause: boolean };
  default_schedule_enabled?: boolean | null;
  default_schedule_start?: string | null;
  default_schedule_end?: string | null;
  gpu_thermal_guard_enabled?: boolean | null;
  gpu_thermal_threshold_c?: number | null;
  gpu_thermal_duration_secs?: number | null;
  gpu_thermal_cooldown_c?: number | null;
  gpu_thermal_auto_resume?: boolean | null;
}

export interface BlockedPeer { peer_id: string; blocked_at_unix: number; source: string; reason: string; }

export interface Transaction {
  req_id: string;
  role: 'consumer' | 'provider' | 'local' | string;
  counterparty_peer_id: string;
  consumer_peer_id: string;
  provider_peer_id: string;
  model: string;
  total_tokens: number;
  local_credit_delta: number;
  status: string;
  reported_at_unix: number;
  settled_at_unix: number;
}

export interface TransactionStats {
  by_model: { model: string; consumed: number; earned: number }[];
  by_peer: { peer_id: string; consumed: number; earned: number }[];
  local_tokens: number;
  swarm_tokens: number;
}

export interface ChatModel { name: string; location?: 'local' | 'remote' | string; source_label?: string; source_kind?: string; vision?: boolean; }
export interface ChatMessage { role: 'user' | 'assistant' | 'system' | string; content: string; attachments?: ChatAttachment[]; searches?: ChatSearch[]; tools?: ChatToolUse[]; }
/** An internet search made for a reply; without `sources` and `error` it is still running. */
export interface ChatSearch { query: string; sources?: { title: string; url: string }[]; error?: string; }
/** A tool of an MCP server used for a reply; without `output`, `error` and `declined` it is not over. */
export interface ChatToolUse {
  server: string; tool: string; arguments?: unknown; output?: string; error?: string; declined?: boolean;
  /** Id to answer with, while it waits for the user. Not saved. */
  approval?: string;
}
export interface ChatSessionSummary { id: string; title: string; model: string; created_at_unix: number; updated_at_unix: number; message_count: number; }
export interface ChatSession { id: string; title: string; model: string; created_at_unix: number; updated_at_unix: number; messages: ChatMessage[]; }

export interface CatalogEntry {
  name: string;
  repo?: string;
  description?: string;
  size_bytes?: number;
  vram_estimate_mb?: number;
  quants?: string[];
  default_quant?: string;
  selectedQuant?: string;
}
