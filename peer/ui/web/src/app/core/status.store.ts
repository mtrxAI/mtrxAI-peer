import { Injectable, computed, signal } from '@angular/core';
import { del, enc, get, patch, post, put } from './api';
import {
  BlockedPeer, ClusterMembership, LlmServer, LobbyConfig, ModelEntry, PeerStatus, PublicCluster,
  ScannedServer, SetupState,
} from './types';
import { displayClusterName } from './format';
import { MOBILE_SURFACE } from './surface';

export interface LiveSample { ts: number; tokensPerSec: number; activeRequests: number; inbound: number; outbound: number; }

/**
 * Single source of truth for `/api/client/status` and the setup state.
 * Polls every 10 s, every 3 s while a "live" page (network pages, overview) is open,
 * and pauses while the tab is hidden.
 */
@Injectable({ providedIn: 'root' })
export class StatusStore {
  readonly mobile = MOBILE_SURFACE;
  readonly status = signal<PeerStatus | null>(null);
  readonly setup = signal<SetupState | null>(null);
  readonly lobbyConfig = signal<LobbyConfig>({ peer_registration: 'open' });
  readonly publicClusters = signal<PublicCluster[]>([]);
  readonly memberships = signal<ClusterMembership[]>([]);
  readonly blockedPeers = signal<BlockedPeer[]>([]);
  readonly scan = signal<{ scanning: boolean; servers: ScannedServer[]; error: string }>({ scanning: false, servers: [], error: '' });
  readonly loadError = signal('');
  readonly lastUpdated = signal(0);
  /** Client-side ring buffer of live traffic, sampled on every status poll (last ~15 min). */
  readonly live = signal<LiveSample[]>([]);

  private timer: ReturnType<typeof setInterval> | null = null;
  private liveViews = 0;
  private inflight: Promise<void> | null = null;

  // ---- derived views ----
  readonly clusters = computed(() => this.status()?.clusters ?? []);
  readonly swarms = computed(() => this.status()?.swarms ?? []);
  readonly servers = computed(() => this.status()?.llm_servers ?? []);
  readonly peers = computed(() => this.status()?.connections?.peers ?? []);
  readonly localModels = computed(() => this.status()?.local_models ?? []);
  readonly networkModels = computed(() => this.status()?.network_models ?? []);
  readonly hiddenModels = computed(() => new Set(this.status()?.hidden_models ?? []));
  readonly uniqueModelCount = computed(() => {
    const names = new Set<string>();
    for (const m of this.localModels()) if (m?.name) names.add(m.name);
    for (const m of this.networkModels()) if (m?.name) names.add(m.name);
    return names.size;
  });
  readonly pendingOffers = computed(() => {
    const s = this.status();
    if (!s) return 0;
    const a = s.auto_approve_run_model_request ? 0 : (s.incoming_model_offers?.length ?? 0);
    const b = s.auto_approve_inference_connections ? 0 : (s.incoming_connection_offers?.length ?? 0);
    return a + b;
  });
  readonly trafficNow = computed(() => {
    let tokensPerSec = 0, activeRequests = 0, warningPeers = 0;
    for (const p of this.peers()) {
      const s = p.stats;
      if (!s) continue;
      tokensPerSec += s.tokens_per_sec ?? 0;
      activeRequests += s.active_requests ?? 0;
      if (s.warnings?.length) warningPeers++;
    }
    return { tokensPerSec, activeRequests, warningPeers };
  });
  readonly connectedClusters = computed(() => this.clusters().filter((c) => c.connected && c.lobby_connected).length);
  readonly connectedSwarms = computed(() => this.swarms().filter((s) => s.connected && s.p2p_connected).length);
  readonly connectedServers = computed(() => this.servers().filter((s) => s.attached && s.connected).length);

  constructor() {
    document.addEventListener('visibilitychange', () => {
      if (document.hidden) this.stopTimer();
      else if (this.setup()?.complete) {
        void this.refresh();
        this.restartTimer();
      }
    });
  }

  async init(): Promise<void> {
    await Promise.all([this.loadLobbyConfig(), this.loadPublicClusters()]);
    await this.refreshSetup();
    await Promise.all([this.refreshMemberships(), this.refresh()]);
    if (this.setup()?.complete) await this.enterDashboard();
  }

  async enterDashboard(): Promise<void> {
    void this.loadBlockedPeers();
    if (!this.mobile) void this.scanLlm();
    this.restartTimer();
  }

  /** Pages showing live data call this on init and the returned function on destroy. */
  useLive(): () => void {
    this.liveViews++;
    this.restartTimer();
    let done = false;
    return () => {
      if (done) return;
      done = true;
      this.liveViews = Math.max(0, this.liveViews - 1);
      this.restartTimer();
    };
  }

  private stopTimer() {
    if (this.timer) clearInterval(this.timer);
    this.timer = null;
  }

  private restartTimer() {
    this.stopTimer();
    if (!this.setup()?.complete || document.hidden) return;
    const ms = this.liveViews > 0 ? 3000 : 10000;
    this.timer = setInterval(() => void this.refresh(), ms);
  }

  refresh(): Promise<void> {
    if (this.inflight) return this.inflight;
    this.inflight = (async () => {
      try {
        const s = await get<PeerStatus>('/api/client/status');
        this.status.set(s);
        this.loadError.set('');
        this.lastUpdated.set(Date.now());
        this.recordLive(s);
      } catch (e) {
        this.loadError.set(e instanceof Error ? e.message : String(e));
      } finally {
        this.inflight = null;
      }
    })();
    return this.inflight;
  }

  private recordLive(s: PeerStatus) {
    let tokensPerSec = 0, activeRequests = 0;
    for (const p of s.connections?.peers ?? []) {
      tokensPerSec += p.stats?.tokens_per_sec ?? 0;
      activeRequests += p.stats?.active_requests ?? 0;
    }
    const now = Date.now();
    const sample: LiveSample = {
      ts: now, tokensPerSec, activeRequests,
      inbound: s.connections?.inbound_count ?? 0, outbound: s.connections?.outbound_count ?? 0,
    };
    this.live.update((arr) => [...arr.filter((x) => now - x.ts < 15 * 60_000), sample]);
  }

  patchStatus(p: Partial<PeerStatus>) {
    const s = this.status();
    if (s) this.status.set({ ...s, ...p });
  }

  // ---- setup ----
  async loadLobbyConfig() {
    try { this.lobbyConfig.set(await get<LobbyConfig>('/api/client/lobby-config')); } catch { /* keep default */ }
  }
  async loadPublicClusters() {
    try { this.publicClusters.set(await get<PublicCluster[]>('/api/client/clusters/public')); } catch { /* lobby offline */ }
  }
  async refreshSetup() {
    this.setup.set(await get<SetupState>('/api/client/setup'));
  }
  async refreshMemberships() {
    try {
      const d = await get<{ clusters: ClusterMembership[] }>('/api/client/clusters');
      this.memberships.set(d.clusters ?? []);
    } catch { /* ignore */ }
  }
  async completeSetup() {
    const s = await post<SetupState>('/api/client/setup/complete');
    this.setup.set(s);
    await this.refresh();
    await this.enterDashboard();
  }

  // ---- network-wide actions ----
  async networkAction(action: 'disconnect-all' | 'connect-all') {
    await post('/api/client/network/' + action);
    await this.refresh();
  }
  async pauseAll(enabled: boolean) {
    await post('/api/client/network/pause-all', { enabled });
    await this.refresh();
  }

  // ---- clusters ----
  async joinCluster(body: { name: string; cluster_id?: string; password?: string }) {
    await post('/api/client/clusters/join', body);
    await this.afterMembershipChange();
  }
  async createCluster(body: { name: string | null; password?: string; required_attestation_flags?: number }): Promise<string> {
    const d = await post<{ cluster_id: string }>('/api/client/clusters/create', { ...body, visibility: 'private' });
    await this.afterMembershipChange();
    return d.cluster_id;
  }
  async setClusterRules(id: string, required_attestation_flags: number) {
    await put('/api/client/clusters/' + enc(id) + '/rules', { required_attestation_flags });
    await this.refresh();
  }
  async leaveCluster(id: string) {
    await del('/api/client/clusters/' + enc(id));
    await this.afterMembershipChange();
  }
  async setClusterConnected(id: string, connect: boolean) {
    await post('/api/client/clusters/' + enc(id) + (connect ? '/connect' : '/disconnect'));
    await this.refresh();
  }
  /** Mirrors the previous UI: the body's `enabled` is the *current* accepting state (true = enter maintenance). */
  async toggleClusterMaintenance(id: string, acceptingJobs: boolean) {
    await post('/api/client/clusters/' + enc(id) + '/maintenance', { enabled: acceptingJobs });
    await this.refresh();
  }
  async saveClusterSchedule(id: string, p: { enabled?: boolean; start?: string; end?: string }) {
    await put('/api/client/clusters/' + enc(id) + '/schedule', p);
    await this.refresh();
  }

  // ---- swarms ----
  async createSwarm(name: string | null, required_attestation_flags: number): Promise<{ swarm_id: string; p2p_token: string; name?: string }> {
    const d = await post('/api/client/swarms', { name, required_attestation_flags });
    await this.afterMembershipChange();
    return d;
  }
  async joinSwarm(token: string, name: string | null): Promise<{ swarm_id: string; name?: string }> {
    const d = await post('/api/client/swarms/join', { p2p_token: token, name });
    await this.afterMembershipChange();
    return d;
  }
  async leaveSwarm(id: string) {
    await del('/api/client/swarms/' + enc(id));
    await this.afterMembershipChange();
  }
  async setSwarmConnected(id: string, connect: boolean) {
    await post('/api/client/swarms/' + enc(id) + (connect ? '/connect' : '/disconnect'));
    await this.refresh();
  }
  async toggleSwarmMaintenance(id: string, acceptingJobs: boolean) {
    await post('/api/client/swarms/' + enc(id) + '/maintenance', { enabled: acceptingJobs });
    await this.refresh();
  }

  private async afterMembershipChange() {
    await this.refreshMemberships();
    if (this.setup()?.complete) await this.refresh();
  }

  // ---- model requests / offers ----
  async requestModel(model: string, target: { cluster_id?: string; swarm_id?: string }) {
    await post('/api/client/models/request', { model, ...target });
    await this.refresh();
  }
  async runLocal(body: { model: string; server_id?: string; hf_repo?: string; quant?: string; flags?: string }) {
    await post('/api/client/models/run-local', body);
    await this.refresh();
  }
  async respondModelOffer(reqId: string, accept: boolean, clusterId?: string) {
    await post('/api/client/models/respond', { req_id: reqId, accept, cluster_id: clusterId });
    await this.refresh();
  }
  async respondConnectionOffer(reqId: string, accept: boolean, clusterId?: string) {
    await post('/api/client/connection/respond', { req_id: reqId, accept, cluster_id: clusterId });
    await this.refresh();
  }

  // ---- LLM servers ----
  async scanLlm() {
    this.scan.update((s) => ({ ...s, scanning: true, error: '' }));
    try {
      const servers = await get<ScannedServer[]>('/api/client/llm/scan');
      this.scan.set({ scanning: false, servers: Array.isArray(servers) ? servers : [], error: '' });
    } catch (e) {
      this.scan.update((s) => ({ ...s, scanning: false, error: 'Scan failed' }));
    }
  }
  isScanAttached(srv: ScannedServer): boolean {
    return this.servers().some((s) => s.url === srv.url && s.kind === srv.kind && s.attached);
  }
  async attachScanned(srv: ScannedServer) {
    await post('/api/client/llm/select', { kind: srv.kind, url: srv.url });
    await this.refresh();
  }
  async addServer(payload: Record<string, unknown>, andAttach: boolean) {
    const d = await post<{ servers: LlmServer[] }>('/api/client/llm/servers', payload);
    if (andAttach) {
      const url = String(payload['url'] || '').replace(/\/$/, '');
      const added = d.servers?.find((s) => s.url === url);
      if (added && !added.attached) await this.attachServer(added.id, false);
    }
    await this.refresh();
  }
  async attachServer(id: string, refresh = true) {
    await post('/api/client/llm/servers/' + enc(id) + '/attach');
    if (refresh) await this.refresh();
  }
  async detachServer(id: string) {
    await post('/api/client/llm/servers/' + enc(id) + '/detach');
    await this.refresh();
  }
  async setAdvertise(id: string, advertise: boolean) {
    await patch('/api/client/llm/servers/' + enc(id), { advertise_to_cluster: advertise });
    await this.refresh();
  }
  async removeServer(id: string) {
    await del('/api/client/llm/servers/' + enc(id));
    await this.refresh();
  }
  async setServerSecrets(id: string, apiKey: string | null, adminToken?: string | null) {
    await put('/api/client/llm/servers/' + enc(id) + '/api-key', { api_key: apiKey });
    if (adminToken !== undefined) await put('/api/client/llm/servers/' + enc(id) + '/admin-token', { admin_token: adminToken });
    await this.refresh();
  }

  // ---- local models ----
  async modelAction(name: string, action: 'load' | 'unload' | 'delete') {
    if (action === 'delete') await del('/api/client/models/' + enc(name));
    else await post('/api/client/models/' + enc(name) + '/' + action);
    await this.refresh();
  }
  async setModelVisibility(name: string, visible: boolean) {
    const d = await patch<{ hidden_models: string[] }>('/api/client/models/visibility', { name, visible });
    this.patchStatus({ hidden_models: d.hidden_models ?? [] });
  }
  async setAllModelsVisibility(visible: boolean) {
    const d = await post<{ hidden_models: string[] }>('/api/client/models/visibility/bulk', { visible });
    this.patchStatus({ hidden_models: d.hidden_models ?? [] });
  }

  // ---- peers ----
  async loadBlockedPeers() {
    try {
      const d = await get<{ peers: BlockedPeer[] }>('/api/client/peers/blocked');
      this.blockedPeers.set(d.peers ?? []);
    } catch { /* ignore */ }
  }
  async blockPeer(id: string) {
    await post('/api/client/peers/' + enc(id) + '/block', {});
    await Promise.all([this.refresh(), this.loadBlockedPeers()]);
  }
  async unblockPeer(id: string) {
    await del('/api/client/peers/' + enc(id) + '/block');
    await Promise.all([this.refresh(), this.loadBlockedPeers()]);
  }
  async reportPeer(id: string, reason: string) {
    await post('/api/client/peers/' + enc(id) + '/report', { reason });
    await Promise.all([this.refresh(), this.loadBlockedPeers()]);
  }

  // ---- settings ----
  async saveSettings(p: Record<string, unknown>) {
    const d = await put<Partial<PeerStatus>>('/api/client/settings', p);
    this.patchStatus(d);
    return d;
  }

  // ---- naming helpers ----
  clusterLabel(id?: string | null): string {
    if (!id) return '';
    const c = this.clusters().find((r) => r.cluster_id === id);
    return displayClusterName(c?.name) || id.slice(0, 8);
  }
  swarmLabel(id?: string | null): string {
    if (!id) return '';
    const s = this.swarms().find((r) => r.swarm_id === id);
    return s?.name || id.slice(0, 8);
  }
  serverFor(m: ModelEntry): LlmServer | undefined {
    return this.servers().find((s) => String(s.id) === String(m._source_server ?? ''));
  }
}
