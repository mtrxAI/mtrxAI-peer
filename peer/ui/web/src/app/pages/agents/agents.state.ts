import { Injectable, computed, signal } from '@angular/core';
import { api, enc, errMsg } from '../../core/api';
import { documentText, isDocument, isImage, toBase64 } from '../../core/files';
import { MOBILE_SURFACE } from '../../core/surface';
import { ChatModel } from '../../core/types';
import type { AgentProject } from './projects';

export interface Mount { host: string; container: string; mode: 'rw' | 'ro'; }
export interface Remote { remote_id: string; name: string; }
export interface MultiModelRoute { task: string; effort?: string | null; model: string; description?: string; }
export interface MultiModelProfile { id: string; name: string; description?: string; planner_model?: string | null; max_depth?: number; max_subtasks?: number; routes: MultiModelRoute[]; }
export interface AgentInfo {
  enabled: boolean;
  docker: { available: boolean; error?: string; engine?: string; version?: string; path?: string };
  allowed_mount_roots?: string[];
  default_image?: string;
  default_model?: string;
  default_approval?: string;
  default_network?: string;
  link_peer_id?: string;
  /** Missing on peers that cannot take files yet. */
  max_upload_bytes?: number;
  /** Missing on peers whose sessions keep the model they started with. */
  switch_model?: boolean;
  /** Sessions can open ports; missing on peers that do not know them. */
  ports?: boolean;
  /** The sessions of a project share one container; missing on peers that make one per session. */
  project_sandbox?: boolean;
  /** Names of the enabled MCP servers. */
  mcp_servers?: string[];
  /** Projects choose their MCP servers; missing on peers whose projects cannot. */
  project_mcp?: boolean;
  /** The peer keeps the projects; for older ones this browser does. */
  projects?: boolean;
  /** Set when asked from a paired device: may it approve changes to the peer with its PIN? */
  device_approvals?: 'on' | 'off' | 'locked' | null;
  multi_model_profiles?: MultiModelProfile[];
  /** `container_supported: false` on phones: agents run on the device, only inside `workspace_root`. */
  execution?: { default?: string; host_available?: boolean; container_supported?: boolean; workspace_root?: string | null; /** What confines sessions on the computer; null when they are not confined. */ host_protection?: { name: string; network: boolean; /** Whether protected agents can open ports. */ listen?: boolean } | null };
}
export interface SessionMeta {
  id: string; title: string; status: string; model: string; mounts: { host: string; container: string; mode: string }[];
  updated_at?: number; approval_mode?: string; todos?: Todo[]; image?: string; network?: string; schedule_id?: string | null; multi_model?: { id: string; name: string } | null; execution?: string;
  /** Runs on the computer without "Protect this computer". */
  unprotected?: boolean;
  /** Open ports, as `8080:3000/tcp` (computer:sandbox). */
  ports?: string[];
  /** Id of the project it was started in; its container sessions share one sandbox. */
  project?: string;
}
export interface Todo { content: string; status: string; }
export interface PlanNode {
  id: string; title: string; status: string; depth: number; task?: string; effort?: string; model: string; route_note?: string;
  description?: string; result?: string; error?: string; tool_calls?: number; started_at?: number; finished_at?: number; children?: PlanNode[];
}
/** Configuration change an agent asks for (built-in `mtrxai` MCP server). */
export interface ChangeRequest { title: string; changes: { label: string; from?: string; to?: string }[]; warnings?: string[]; /** Beyond what a paired device may approve without its PIN. */ owner_only?: boolean; }
export interface Item {
  key: string; kind: 'user' | 'assistant' | 'error' | 'tool' | 'note'; text?: string; voice?: boolean; files?: { name: string; size?: number }[]; task_id?: string | null;
  call_id?: string; name?: string; args?: Record<string, any>; output?: string | null; ok?: boolean | null; pending?: boolean; approved?: boolean | null; open?: boolean; change?: ChangeRequest | null; challenge?: string; by_device?: string; pin?: string;
}
export interface Schedule {
  id: string; name: string; prompt: string; enabled: boolean; schedule: { kind: string; at?: number; every_minutes?: number; time?: string; days?: number[] };
  next_run_at?: number; last_run_at?: number; last_error?: string; model?: string; mounts?: { host: string; container: string; mode: string }[];
  /** Id of the project it was made in. */
  project?: string;
}
export interface ProjectData {
  projects: AgentProject[];
  /** Sessions moved to a project by hand: session id -> project id, '' for none. */
  sessions: Record<string, string>;
  /** The same for schedules. */
  schedules: Record<string, string>;
}
export interface Device { device_id: string; name: string; claimed: boolean; last_seen_at?: number; approvals?: 'on' | 'off' | 'locked'; }

/** A file waiting to be sent; `sent` once it is on the target. */
export interface AgentFile { file: File; name: string; size: number; image?: string; sent?: { name: string; derived?: boolean }[]; }
/** Fits a call over the device link (1 MB of JSON). */
const CHUNK_BYTES = 512 * 1024;

export const blankMount = (i: number): Mount => ({ host: '', container: i === 0 ? '/workspace' : '/workspace' + i, mode: 'rw' });

/**
 * Coding-agent harness client (port of the previous agents.js). Calls go to this peer, or are relayed to a
 * paired peer through /api/client/agent/remotes/:id/call.
 */
@Injectable({ providedIn: 'root' })
export class AgentsState {
  readonly mobile = MOBILE_SURFACE;
  readonly target = signal<string>('local');
  readonly remotes = signal<Remote[]>([]);
  readonly info = signal<AgentInfo | null>(null);
  readonly infoError = signal('');
  /** The target has no containers (a phone): container options are hidden and folders live in the app's own folder. */
  readonly onDevice = computed(() => this.info()?.execution?.container_supported === false);
  /** Sessions that run directly on the target computer are confined to their folders. */
  readonly hostProtected = computed(() => !!this.info()?.execution?.host_protection);
  /** Sessions can go without the protection one by one; only on the computer itself. */
  readonly mayUnprotect = computed(() => this.hostProtected() && !this.isRemote());
  private deviceRoot = computed(() => (this.info()?.execution?.workspace_root || '').replace(/\/+$/, ''));
  readonly sessions = signal<SessionMeta[]>([]);
  readonly loading = signal(false);
  readonly modelList = signal<ChatModel[]>([]);
  readonly models = computed(() => [...new Set(this.modelList().map((m) => m.name).filter(Boolean))]);
  readonly error = signal('');

  /** Folder as shown to the user: its name inside the app folder on a phone, the full path elsewhere. */
  folderLabel(host: string): string {
    const root = this.deviceRoot();
    if (!this.onDevice() || !root) return host;
    return host === root ? 'All agent files' : host.startsWith(root + '/') ? host.slice(root.length + 1) : host;
  }
  /** Path of a named folder on a phone. The peer creates it on first use. */
  deviceFolder(name: string): string {
    const n = name.replace(/^[\/.\s]+/, '');
    return n ? this.deviceRoot() + '/' + n : '';
  }

  /** First folder of a new session or schedule. */
  firstMount(): Mount {
    return { ...blankMount(0), host: this.onDevice() ? this.deviceFolder('workspace') : this.info()?.allowed_mount_roots?.[0] ?? '' };
  }

  // open session
  readonly current = signal<SessionMeta | null>(null);
  readonly items = signal<Item[]>([]);
  readonly status = signal('');
  /** The message being written. */
  readonly input = signal('');
  readonly files = signal<AgentFile[]>([]);
  readonly uploading = signal('');
  readonly todos = signal<Todo[]>([]);
  readonly ctx = signal<any>(null);
  readonly plans = signal<PlanNode[]>([]);
  readonly planIdx = signal(-1);
  private planPinned = false;
  private toolIndex = new Map<string, Item>();
  private lastSeq = 0;
  private pollGen = 0;
  private active = false;
  private listTimer: ReturnType<typeof setInterval> | undefined;
  private syncing = false;
  onEvent: (() => void) | null = null;

  readonly schedules = signal<Schedule[]>([]);
  /** Projects kept by the target; null until they are loaded, and for peers that do not keep them. */
  readonly projectData = signal<ProjectData | null>(null);
  readonly devices = signal<Device[]>([]);
  /** Can paired devices reach this computer from another network? */
  readonly relay = signal<'ready' | 'connecting' | 'off' | null>(null);

  // voice
  readonly speak = signal(localStorage.getItem('mtrxai_agent_speak') === '1');
  readonly autoSend = signal(localStorage.getItem('mtrxai_agent_autosend') !== '0');
  readonly recording = signal(false);
  readonly transcribing = signal(false);
  readonly recSeconds = signal(0);
  readonly voiceError = signal('');
  private recorder: MediaRecorder | null = null;
  private recStream: MediaStream | null = null;
  private recTimer: ReturnType<typeof setInterval> | null = null;
  private chunks: Blob[] = [];
  private audioQueue: string[] = [];
  private audio: HTMLAudioElement | null = null;

  readonly isRemote = computed(() => this.target() !== 'local');
  readonly targetName = computed(() => {
    if (!this.isRemote()) return this.mobile ? 'This phone' : 'This peer';
    return this.remotes().find((r) => r.remote_id === this.target())?.name ?? 'Remote peer';
  });
  readonly busy = computed(() => ['running', 'starting', 'waiting_approval'].includes(this.status()));
  readonly profiles = computed(() => this.info()?.multi_model_profiles ?? []);
  readonly currentPlan = computed(() => this.plans()[this.planIdx()] ?? null);

  localApi<T = any>(method: string, path: string, body?: unknown) { return api<T>(method, path, body); }

  api<T = any>(method: string, path: string, body?: unknown): Promise<T> {
    if (!this.isRemote()) return api<T>(method, path, body);
    return api<T>('POST', '/api/client/agent/remotes/' + enc(this.target()) + '/call', { method, path, body: body === undefined ? null : body });
  }

  async init() {
    await this.loadRemotes();
    const saved = localStorage.getItem('mtrxai_agent_target');
    if (saved && (saved === 'local' || this.remotes().some((r) => r.remote_id === saved))) this.target.set(saved);
    else if (this.mobile && this.remotes().length) this.target.set(this.remotes()[0].remote_id);
  }

  setActive(active: boolean) {
    this.active = active;
    clearInterval(this.listTimer);
    if (!active) this.pollGen++;
    else {
      if (this.current()) this.startPolling(false);
      this.listTimer = setInterval(() => void this.syncLists(), 8000);
    }
  }

  /** Projects and sessions may be added on another device while the list is on screen. */
  private async syncLists() {
    if (this.current() || this.loading() || this.syncing || document.hidden || !this.info()) return;
    this.syncing = true;
    try { await this.loadLists(); } catch { /* the lists stay as they were */ } finally { this.syncing = false; }
  }

  private async loadLists() {
    const target = this.target();
    const [sessions, schedules, projects] = await Promise.all([
      this.api<{ sessions: SessionMeta[] }>('GET', '/api/client/agent/sessions'),
      // Schedules are grouped into projects too; a failure here must not hide the sessions.
      this.api<{ schedules: Schedule[] }>('GET', '/api/client/agent/schedules').catch(() => null),
      this.info()?.projects ? this.api<ProjectData>('GET', '/api/client/agent/projects') : null,
    ]);
    if (target !== this.target()) return;
    // Together, so that no session shows outside its project for a moment.
    this.sessions.set(sessions.sessions ?? []);
    this.schedules.set(schedules?.schedules ?? []);
    this.projectData.set(projects);
  }

  /** Changes to projects answer with all of them. */
  async changeProjects(method: 'PUT' | 'DELETE', path: string, body?: unknown) {
    const target = this.target();
    const d = await this.api<ProjectData>(method, '/api/client/agent/' + path, body);
    if (target === this.target()) this.projectData.set(d);
  }

  async setTarget(t: string) {
    this.target.set(t);
    localStorage.setItem('mtrxai_agent_target', t);
    this.pollGen++;
    this.current.set(null);
    this.projectData.set(null);
    await this.refresh();
  }

  async loadRemotes() {
    try { this.remotes.set((await api<{ remotes: Remote[] }>('GET', '/api/client/agent/remotes')).remotes ?? []); }
    catch { this.remotes.set([]); }
  }

  async refresh() {
    this.loading.set(true);
    this.error.set('');
    try {
      this.info.set(await this.api<AgentInfo>('GET', '/api/client/agent/info'));
      this.infoError.set('');
      await this.loadLists();
    } catch (e) {
      this.infoError.set(errMsg(e));
      this.sessions.set([]);
    } finally {
      this.loading.set(false);
    }
  }

  async loadModels() {
    try {
      this.modelList.set((await this.api<{ models: ChatModel[] }>('GET', '/api/client/chat/models')).models ?? []);
    } catch { this.modelList.set([]); }
  }

  async browse(path: string | null): Promise<{ path: string | null; dirs: string[]; roots: string[] }> {
    return this.api('GET', '/api/client/agent/browse' + (path ? '?path=' + enc(path) : ''));
  }

  async createSession(body: Record<string, unknown>): Promise<SessionMeta> {
    const d = await this.api<{ session: SessionMeta }>('POST', '/api/client/agent/sessions', body);
    this.openSession(d.session);
    return d.session;
  }

  async deleteSession(id: string) {
    await this.api('DELETE', '/api/client/agent/sessions/' + id);
    if (this.current()?.id === id) this.closeSession();
    await this.refresh();
  }

  openSession(meta: SessionMeta) {
    if (this.current()?.id !== meta.id) { this.input.set(''); this.clearFiles(); }
    this.current.set(meta);
    this.items.set([]);
    this.toolIndex.clear();
    this.lastSeq = 0;
    this.status.set(meta.status);
    this.todos.set(meta.todos ?? []);
    this.ctx.set(null);
    this.plans.set([]);
    this.planIdx.set(-1);
    this.planPinned = false;
    this.startPolling(true);
  }

  closeSession() {
    this.pollGen++;
    this.current.set(null);
    void this.refresh();
  }

  private startPolling(initial: boolean) {
    const gen = ++this.pollGen;
    let first = initial;
    const loop = async () => {
      while (gen === this.pollGen && this.current()) {
        const wait = first ? 0 : this.isRemote() ? 2 : 20;
        try {
          const d = await this.api<any>('GET', '/api/client/agent/sessions/' + this.current()!.id + '/events?after=' + this.lastSeq + '&wait=' + wait);
          if (gen !== this.pollGen) return;
          for (const ev of d.events ?? []) this.applyEvent(ev, !first);
          this.items.update((l) => l.slice());
          this.lastSeq = Math.max(this.lastSeq, d.last_seq || 0);
          this.status.set(d.status);
          this.error.set('');
          this.onEvent?.();
          first = false;
        } catch (e) {
          if (gen !== this.pollGen) return;
          this.error.set(errMsg(e));
          await new Promise((r) => setTimeout(r, 3000));
        }
        if (this.isRemote()) await new Promise((r) => setTimeout(r, 1200));
        if (!this.active) return;
      }
    };
    void loop();
  }

  private applyEvent(ev: any, live: boolean) {
    const items = this.items();
    switch (ev.type) {
      case 'user_message': items.push({ key: 'e' + ev.seq, kind: 'user', text: ev.text, voice: ev.via_voice, files: (ev.attachments ?? []).filter((a: any) => !a.derived) }); break;
      case 'assistant_message':
        items.push({ key: 'e' + ev.seq, kind: 'assistant', text: ev.text, task_id: ev.task_id || null });
        if (live && this.speak()) void this.say(ev.text);
        break;
      case 'tool_call': {
        const it: Item = { key: 'e' + ev.seq, kind: 'tool', task_id: ev.task_id || null, call_id: ev.call_id, name: ev.name, args: ev.arguments || {}, output: null, ok: null, pending: false, approved: null, open: false };
        this.toolIndex.set(ev.call_id, it);
        items.push(it);
        break;
      }
      case 'tool_result': { const it = this.toolIndex.get(ev.call_id); if (it) { it.output = ev.output; it.ok = ev.ok; } break; }
      case 'approval_required': {
        const it = this.toolIndex.get(ev.call_id);
        if (it) { it.pending = true; it.change = ev.change ?? null; it.challenge = ev.challenge; it.open = !it.change; }
        if (live && ev.change?.owner_only && this.isRemote()) void this.refreshInfo();
        if (live && navigator.vibrate) navigator.vibrate(120);
        break;
      }
      case 'approval_resolved': { const it = this.toolIndex.get(ev.call_id); if (it) { it.pending = false; it.approved = ev.approved; it.by_device = ev.by_device; it.pin = ''; } break; }
      case 'session_updated':
        if (ev.model) items.push({ key: 'e' + ev.seq, kind: 'note', text: 'Model changed to ' + ev.model });
        if (live) void this.reloadCurrent();
        break;
      case 'error': items.push({ key: 'e' + ev.seq, kind: 'error', text: ev.message, task_id: ev.task_id || null }); break;
      case 'todos': this.todos.set(ev.todos ?? []); break;
      case 'context':
        this.ctx.set(ev);
        (ev.warnings ?? []).forEach((w: string, i: number) => items.push({ key: 'e' + ev.seq + 'w' + i, kind: 'error', text: w }));
        break;
      case 'plan': {
        const plans = this.plans().slice();
        const i = plans.findIndex((p) => p.id === ev.root.id);
        if (i >= 0) plans.splice(i, 1, ev.root); else plans.push(ev.root);
        this.plans.set(plans);
        if (!this.planPinned || this.planIdx() < 0) this.planIdx.set(plans.length - 1);
        break;
      }
    }
  }

  /** The agent changed its own folders, model, ... */
  private async reloadCurrent() {
    const id = this.current()?.id;
    if (!id) return;
    try {
      const d = await this.api<{ session: SessionMeta }>('GET', '/api/client/agent/sessions/' + id);
      if (this.current()?.id === id) this.current.set(d.session);
    } catch { /* shown again with the next reload */ }
  }

  pickPlan(i: number) {
    this.planIdx.set(i);
    this.planPinned = i !== this.plans().length - 1;
  }

  addFiles(files: File[]) {
    const max = this.info()?.max_upload_bytes ?? 0;
    const big = files.filter((f) => f.size > max);
    const ok = files.filter((f) => f.size <= max).map((file) => ({ file, name: file.name, size: file.size, image: isImage(file) ? URL.createObjectURL(file) : undefined }));
    this.files.update((l) => [...l, ...ok]);
    if (big.length) throw new Error(big.map((f) => f.name).join(', ') + ' is larger than ' + Math.round(max / 1048576) + ' MB');
  }

  removeFile(i: number) {
    const f = this.files()[i];
    if (f?.image) URL.revokeObjectURL(f.image);
    this.files.update((l) => l.filter((_, n) => n !== i));
  }

  private clearFiles() {
    this.files().forEach((f) => f.image && URL.revokeObjectURL(f.image));
    this.files.set([]);
  }

  private async upload(session: string, blob: Blob, name: string): Promise<string> {
    let upload_id: string | undefined;
    for (let offset = 0; ; ) {
      const end = Math.min(offset + CHUNK_BYTES, blob.size);
      const done = end >= blob.size;
      this.uploading.set(name + (blob.size > CHUNK_BYTES ? ' · ' + Math.round((offset / blob.size) * 100) + '%' : ''));
      const d = await this.api<{ upload_id?: string; file?: { name: string } }>('POST', '/api/client/agent/sessions/' + session + '/uploads',
        { name, upload_id, offset, data_b64: await toBase64(blob.slice(offset, end)), done });
      if (done) return d.file!.name;
      upload_id = d.upload_id;
      offset = end;
    }
  }

  /** Sends the files not on the target yet. A PDF or Office file goes with its text, which few sandboxes can extract. */
  private async uploadFiles(session: string) {
    const files = this.files();
    try {
      for (const f of files) {
        if (f.sent) continue;
        const name = await this.upload(session, f.file, f.name);
        const sent: { name: string; derived?: boolean }[] = [{ name }];
        if (isDocument(f.name)) {
          const text = await documentText(f.file).catch(() => '');
          if (text) sent.push({ name: await this.upload(session, new Blob([text]), name + '.txt'), derived: true });
        }
        f.sent = sent;
      }
    } finally {
      this.uploading.set('');
    }
    return files.flatMap((f) => f.sent!);
  }

  async send(text: string, viaVoice = false) {
    const t = text.trim();
    const cur = this.current();
    if ((!t && !this.files().length) || !cur || this.uploading()) return;
    const attachments = await this.uploadFiles(cur.id);
    await this.api('POST', '/api/client/agent/sessions/' + cur.id + '/messages', { text: t, via_voice: viaVoice, attachments: attachments.length ? attachments : undefined });
    if (this.current()?.id !== cur.id) return;
    this.clearFiles();
    this.status.set('running');
    if (this.isRemote()) this.startPolling(false);
  }

  async setProtection(on: boolean) {
    const d = await this.api<{ session: SessionMeta }>('PUT', '/api/client/agent/sessions/' + this.current()!.id + '/protection', { protected: on });
    this.current.set(d.session);
  }

  /** Change what answers from now on: a model, or a multi-model profile (the current model stays its fallback). */
  async setModel(choice: { model: string } | { multi_model: string }) {
    const id = this.current()!.id;
    const d = await this.api<{ session: SessionMeta }>('PUT', '/api/client/agent/sessions/' + id + '/model', choice);
    if (this.current()?.id === id) this.current.set(d.session);
  }

  async setPorts(id: string, ports: string[]) {
    const d = await this.api<{ session: SessionMeta }>('PUT', '/api/client/agent/sessions/' + id + '/ports', { ports });
    if (this.current()?.id === id) this.current.set(d.session);
  }

  /** New folders, image, network and ports for the sandbox of a project, once it has one. */
  async setProjectSandbox(id: string, sandbox: Record<string, unknown>) {
    const d = await this.api<{ session: SessionMeta | null }>('PUT', '/api/client/agent/projects/' + enc(id) + '/sandbox', sandbox);
    if (d.session && this.current()?.id === d.session.id) this.current.set(d.session);
    await this.refresh();
  }

  /** An approval that needs this device's PIN, because the agent runs on another peer. */
  needsPin(it: Item): boolean { return !!it.change?.owner_only && this.isRemote(); }

  /** What the target allows may have changed on it since the page was opened. */
  async refreshInfo() {
    try { this.info.set(await this.api<AgentInfo>('GET', '/api/client/agent/info')); } catch { /* keep the last answer */ }
  }

  async approve(it: Item, ok: boolean, always = false) {
    await this.api('POST', '/api/client/agent/sessions/' + this.current()!.id + '/approvals/' + enc(it.call_id!), { approve: ok, always, challenge: it.challenge, pin: ok && it.pin ? it.pin : undefined });
    it.pin = '';
    it.pending = false;
    it.approved = ok;
    this.items.update((l) => l.slice());
  }

  async cancel() {
    await this.api('POST', '/api/client/agent/sessions/' + this.current()!.id + '/cancel');
  }

  // ---- schedules ----
  async loadSchedules() {
    this.schedules.set((await this.api<{ schedules: Schedule[] }>('GET', '/api/client/agent/schedules')).schedules ?? []);
  }
  async createSchedule(body: Record<string, unknown>): Promise<Schedule | null> {
    const d = await this.api<{ schedule?: Schedule }>('POST', '/api/client/agent/schedules', body);
    await this.loadSchedules();
    return d?.schedule ?? null;
  }
  async toggleSchedule(t: Schedule) { await this.api('PUT', '/api/client/agent/schedules/' + t.id, { enabled: !t.enabled }); await this.loadSchedules(); }
  async deleteSchedule(t: Schedule) { await this.api('DELETE', '/api/client/agent/schedules/' + t.id); await this.loadSchedules(); }
  async runSchedule(t: Schedule) {
    const d = await this.api<{ session_id: string }>('POST', '/api/client/agent/schedules/' + t.id + '/run');
    await this.loadSchedules();
    const s = await this.api<{ session: SessionMeta }>('GET', '/api/client/agent/sessions/' + d.session_id);
    this.openSession(s.session);
  }

  // ---- pairing ----
  async loadDevices() {
    try {
      const d = await api<{ devices: Device[]; relay?: 'ready' | 'connecting' | 'off' | null }>('GET', '/api/client/agent/devices');
      this.devices.set(d.devices ?? []);
      this.relay.set(d.relay ?? null);
    } catch { this.devices.set([]); this.relay.set(null); }
  }
  async createPairing(name: string): Promise<string> {
    const d = await api<{ code: string }>('POST', '/api/client/agent/pairing', { name: name || undefined });
    await this.loadDevices();
    return d.code;
  }
  async setApprovalPin(id: string, pin: string | null) { await api('PUT', '/api/client/agent/devices/' + id + '/approval-pin', { pin }); await this.loadDevices(); }
  async revokeDevice(id: string) { await api('DELETE', '/api/client/agent/devices/' + id); await this.loadDevices(); }
  async addRemote(code: string): Promise<string> {
    const d = await api<{ remote: Remote; warning?: string }>('POST', '/api/client/agent/remotes', { code });
    await this.loadRemotes();
    await this.setTarget(d.remote.remote_id);
    return d.warning || 'Paired with ' + d.remote.name + '.';
  }
  async removeRemote(id: string) {
    await api('DELETE', '/api/client/agent/remotes/' + id);
    await this.loadRemotes();
    if (this.target() === id) await this.setTarget('local');
  }

  // ---- voice ----
  toggleSpeak() {
    this.speak.update((v) => !v);
    localStorage.setItem('mtrxai_agent_speak', this.speak() ? '1' : '0');
    if (!this.speak()) this.stopAudio();
  }
  toggleAutoSend() {
    this.autoSend.update((v) => !v);
    localStorage.setItem('mtrxai_agent_autosend', this.autoSend() ? '1' : '0');
  }

  /** Records up to 60 s, transcribes on this peer (or a paired one), then calls `done(text)`. */
  async toggleRecord(done: (text: string) => void) {
    if (this.recording()) { this.stopRecord(); return; }
    this.voiceError.set('');
    if (!navigator.mediaDevices || !(window as any).MediaRecorder) { this.voiceError.set('Voice recording is not supported in this browser.'); return; }
    try {
      const stream = await navigator.mediaDevices.getUserMedia({ audio: true });
      const prefs = ['audio/webm;codecs=opus', 'audio/ogg;codecs=opus', 'audio/mp4', 'audio/webm'];
      const mimeType = prefs.find((m) => MediaRecorder.isTypeSupported?.(m)) || '';
      const rec = new MediaRecorder(stream, mimeType ? { mimeType, audioBitsPerSecond: 32000 } : undefined);
      this.chunks = [];
      rec.ondataavailable = (e) => { if (e.data?.size) this.chunks.push(e.data); };
      rec.onstop = () => void this.finishRecord(rec.mimeType || mimeType || 'audio/webm', done);
      rec.start(250);
      this.recorder = rec;
      this.recStream = stream;
      this.recording.set(true);
      this.recSeconds.set(0);
      this.recTimer = setInterval(() => { this.recSeconds.update((s) => s + 1); if (this.recSeconds() >= 60) this.stopRecord(); }, 1000);
    } catch (e) {
      this.voiceError.set('Microphone unavailable: ' + errMsg(e));
    }
  }

  stopRecord() {
    if (this.recTimer) clearInterval(this.recTimer);
    this.recording.set(false);
    try { if (this.recorder && this.recorder.state !== 'inactive') this.recorder.stop(); } catch { /* ignore */ }
    this.recStream?.getTracks().forEach((t) => t.stop());
    this.recStream = null;
  }

  private async finishRecord(mime: string, done: (text: string) => void) {
    const blob = new Blob(this.chunks, { type: mime });
    this.chunks = [];
    if (blob.size < 1200) { this.voiceError.set('Recording too short.'); return; }
    this.transcribing.set(true);
    try {
      const audio_b64 = await new Promise<string>((res, rej) => {
        const r = new FileReader();
        r.onload = () => res(String(r.result).split(',')[1] || '');
        r.onerror = rej;
        r.readAsDataURL(blob);
      });
      const d = await api<{ text: string }>('POST', '/api/client/speech/transcribe', { audio_b64, mime });
      const text = (d.text || '').trim();
      if (!text) this.voiceError.set('No speech recognised.');
      else done(text);
    } catch (e) {
      this.voiceError.set(errMsg(e));
    } finally {
      this.transcribing.set(false);
    }
  }

  async say(md: string) {
    const text = (md || '').replace(/```[\s\S]*?```/g, ' (code omitted) ').replace(/`([^`]*)`/g, '$1').replace(/[#*_>~-]+/g, ' ')
      .replace(/\[([^\]]+)\]\([^)]+\)/g, '$1').replace(/\s+/g, ' ').trim().slice(0, 1500);
    if (!text) return;
    try {
      const d = await api<{ mime?: string; audio_b64: string }>('POST', '/api/client/speech/synthesize', { text });
      this.audioQueue.push('data:' + (d.mime || 'audio/mpeg') + ';base64,' + d.audio_b64);
      this.playNext();
    } catch {
      if (window.speechSynthesis) {
        const u = new SpeechSynthesisUtterance(text);
        u.lang = navigator.language || 'en-US';
        window.speechSynthesis.speak(u);
      }
    }
  }

  private playNext() {
    if (this.audio || !this.audioQueue.length) return;
    const a = new Audio(this.audioQueue.shift()!);
    this.audio = a;
    const next = () => { this.audio = null; this.playNext(); };
    a.onended = next;
    a.onerror = next;
    a.play().catch(next);
  }

  stopAudio() {
    this.audioQueue = [];
    try { this.audio?.pause(); } catch { /* ignore */ }
    this.audio = null;
    window.speechSynthesis?.cancel();
  }
}

// ---------- pure helpers ----------
/** Tools agents use to read and change their own configuration. */
const SELF_TOOLS = 'mcp__mtrxai__';

function selfToolSummary(it: Item): string {
  const a = it.args || {};
  switch (it.name!.slice(SELF_TOOLS.length)) {
    case 'get_configuration': return 'Read configuration: ' + (a['section'] || 'session');
    case 'add_folder': return 'Use folder ' + (a['path'] || '') + (a['mode'] === 'rw' ? '' : ' (read-only)');
    case 'remove_folder': return 'Remove folder ' + (a['path'] || '');
    case 'update_session': return 'Change this session';
    case 'update_settings': return 'Change agent settings';
    case 'save_mcp_server': return 'Save MCP server ' + (a['name'] || '');
    case 'save_model_profile': return 'Save model profile ' + (a['name'] || '');
    case 'save_skill': return 'Save skill ' + (a['name'] || '');
    case 'update_schedule': return 'Change scheduled task';
    case 'start_session': return 'Start session ' + (a['title'] || a['prompt'] || '');
    case 'remove': return 'Remove ' + String(a['kind'] || '').replace(/_/g, ' ') + ' ' + (a['id'] || '');
    default: return it.name!;
  }
}

export function toolSummary(it: Item): string {
  const a = it.args || {};
  switch (it.name) {
    case 'bash': return '$ ' + (a['command'] || '');
    case 'read_file': return 'Read ' + String(a['path'] || '').replace(/^(.*[\\/]agent_uploads[\\/][^\\/]+|\/tmp\/uploads)[\\/]/, 'attached file ');
    case 'write_file': return 'Write ' + (a['path'] || '') + (a['content'] ? ' (' + a['content'].length + ' chars)' : '');
    case 'edit_file': return 'Edit ' + (a['path'] || '');
    case 'list_dir': return 'List ' + (a['path'] || '.');
    case 'find_files': return 'Find ' + (a['pattern'] || '') + (a['path'] ? ' in ' + a['path'] : '');
    case 'grep': return 'Search "' + (a['pattern'] || '') + '"' + (a['path'] ? ' in ' + a['path'] : '');
    case 'web_fetch': return 'Fetch ' + (a['url'] || '');
    case 'todo_write': return 'Update task list';
    case 'load_skill': return 'Use skill ' + (a['name'] || '');
    case 'schedule_task': return 'Schedule "' + (a['name'] || a['prompt'] || '') + '"';
    case 'read_preferences': return a['query'] ? 'Look up preferences for "' + a['query'] + '"' : 'Read your preferences';
    case 'save_preference': return 'Remember "' + (a['text'] || '') + '"';
    case 'delete_preference': return 'Forget preference ' + (a['id'] || '');
    case 'read_memory': return a['query'] ? 'Look up "' + a['query'] + '" in memory' : 'Read memory';
    case 'save_memory': return (a['scope'] === 'project' ? 'Remember for the whole project: "' : 'Note to self: "') + (a['text'] || '') + '"';
    case 'delete_memory': return 'Forget ' + (a['scope'] === 'project' ? 'project note ' : 'own note ') + (a['id'] || '');
    default: {
      if (it.name?.startsWith(SELF_TOOLS)) return selfToolSummary(it);
      if (!it.name?.startsWith('mcp__')) return it.name || '';
      const p = it.name.split('__');
      return 'MCP ' + p[1] + ' → ' + p.slice(2).join('__');
    }
  }
}

/** The MCP server a tool belongs to, unless it is the built-in one. */
export function mcpServer(it: Item): string {
  return it.name?.startsWith('mcp__') && !it.name.startsWith(SELF_TOOLS) ? it.name.split('__')[1] : '';
}

export function toolDetail(it: Item): string {
  const a = it.args || {};
  if (it.name === 'edit_file') return '--- old\n' + (a['old_string'] || '') + '\n+++ new\n' + (a['new_string'] || '');
  if (it.name === 'write_file') return a['content'] || '';
  if (it.name === 'bash') return a['command'] || '';
  return JSON.stringify(a, null, 2);
}

export function toolIcon(name?: string): string {
  if (name?.startsWith(SELF_TOOLS)) return name.endsWith('_folder') ? 'folder' : 'tune';
  if (name?.startsWith('mcp__')) return 'extension';
  switch (name) {
    case 'bash': return 'terminal';
    case 'read_file': case 'list_dir': case 'find_files': return 'folder_open';
    case 'write_file': case 'edit_file': return 'edit_document';
    case 'grep': return 'search';
    case 'web_fetch': return 'language';
    case 'todo_write': return 'checklist';
    case 'schedule_task': return 'schedule';
    case 'read_preferences': case 'save_preference': case 'delete_preference': return 'tune';
    case 'read_memory': case 'save_memory': case 'delete_memory': return 'neurology';
    default: return 'build';
  }
}

export const STATUS_LABEL: Record<string, string> = { idle: 'Idle', starting: 'Starting…', running: 'Working…', waiting_approval: 'Waiting for approval', error: 'Error' };
export const TASK_STATUS: Record<string, string> = { pending: 'Waiting', planning: 'Planning…', running: 'Running…', done: 'Done', failed: 'Failed', skipped: 'Skipped', cancelled: 'Cancelled' };

export function scheduleText(t: Schedule): string {
  const s = t.schedule || ({} as Schedule['schedule']);
  const dn = ['', 'Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat', 'Sun'];
  switch (s.kind) {
    case 'once': return 'Once, ' + (s.at ? new Date(s.at * 1000).toLocaleString() : '');
    case 'interval': return 'Every ' + s.every_minutes + ' min';
    case 'daily': return 'Daily at ' + s.time;
    case 'weekly': return (s.days || []).map((d) => dn[d]).join(', ') + ' at ' + s.time;
    default: return '';
  }
}

export function findTask(node: PlanNode | null, id: string | null): PlanNode | null {
  if (!node || !id) return null;
  if (node.id === id) return node;
  for (const c of node.children ?? []) { const f = findTask(c, id); if (f) return f; }
  return null;
}

export function subtreeIds(n: PlanNode): string[] {
  return [n.id, ...(n.children ?? []).flatMap(subtreeIds)];
}

export function planLeaves(n: PlanNode | null): PlanNode[] {
  if (!n) return [];
  if (!n.children?.length) return [n];
  return n.children.flatMap(planLeaves);
}

/** Multi-model plan as an SVG tree: leaves in columns, parents centred; colour = status, dot = effort. */
export function planSvg(root: PlanNode | null, selected: string | null): string {
  if (!root) return '';
  const W = 176, H = 62, GX = 16, GY = 34, P = 8;
  const esc = (t: unknown) => String(t ?? '').replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' })[c]!);
  const cut = (t: unknown, n: number) => { const s = String(t || ''); return s.length > n ? s.slice(0, n - 1) + '…' : s; };
  const pos = new Map<string, { x: number; y: number; n: PlanNode }>();
  let col = 0, maxD = 0;
  const place = (n: PlanNode, d: number): number => {
    maxD = Math.max(maxD, d);
    let cx: number;
    const kids = n.children ?? [];
    if (!kids.length) { cx = col; col += 1; } else { const xs = kids.map((c) => place(c, d + 1)); cx = (xs[0] + xs[xs.length - 1]) / 2; }
    pos.set(n.id, { x: P + cx * (W + GX), y: P + d * (H + GY), n });
    return cx;
  };
  place(root, 0);
  const width = P * 2 + col * (W + GX) - GX, height = P * 2 + (maxD + 1) * (H + GY) - GY;
  const colors: Record<string, [string, string]> = {
    pending: ['#262626', '#525252'], planning: ['#2e1065', '#a78bfa'], running: ['#172554', '#60a5fa'],
    done: ['#052e16', '#4ade80'], failed: ['#450a0a', '#f87171'], skipped: ['#262626', '#737373'], cancelled: ['#262626', '#737373'],
  };
  const effortColor: Record<string, string> = { low: '#4ade80', medium: '#fbbf24', high: '#f87171' };
  const icon: Record<string, string> = { pending: '○', planning: '✎', running: '▸', done: '✓', failed: '✗', skipped: '–', cancelled: '–' };
  let edges = '', nodes = '';
  for (const { x, y, n } of pos.values()) {
    for (const c of n.children ?? []) {
      const q = pos.get(c.id)!;
      const x1 = x + W / 2, y1 = y + H, x2 = q.x + W / 2, y2 = q.y, my = (y1 + y2) / 2;
      edges += `<path d="M${x1} ${y1} C${x1} ${my} ${x2} ${my} ${x2} ${y2}" fill="none" stroke="#525252" stroke-width="1.5"/>`;
    }
    const [fill, stroke] = colors[n.status] || colors['pending'];
    const sel = selected === n.id;
    const active = n.status === 'running' || n.status === 'planning';
    const sub = n.depth === 0 ? 'request · planner' : (n.task + ' · ' + n.effort + ' effort');
    nodes += `<g data-task="${esc(n.id)}" style="cursor:pointer"><title>${esc(n.title + '\n' + (TASK_STATUS[n.status] || n.status) + ' · ' + n.model + (n.route_note ? ' (' + n.route_note + ')' : ''))}</title>`
      + `<rect x="${x}" y="${y}" width="${W}" height="${H}" rx="8" fill="${fill}" stroke="${sel ? '#fafafa' : stroke}" stroke-width="${sel ? 2.5 : 1.5}">`
      + (active ? '<animate attributeName="stroke-opacity" values="1;0.35;1" dur="1.6s" repeatCount="indefinite"/>' : '') + '</rect>'
      + `<text x="${x + 10}" y="${y + 18}" fill="${stroke}" font-size="12" font-weight="600">${esc(icon[n.status] || '')}</text>`
      + `<text x="${x + 24}" y="${y + 18}" fill="#e5e5e5" font-size="12" font-weight="600">${esc(cut(n.title, 20))}</text>`
      + (n.depth > 0 ? `<circle cx="${x + W - 12}" cy="${y + 14}" r="4" fill="${effortColor[n.effort || ''] || '#a3a3a3'}"/>` : '')
      + `<text x="${x + 10}" y="${y + 36}" fill="#a3a3a3" font-size="10.5">${esc(cut(sub, 30))}</text>`
      + `<text x="${x + 10}" y="${y + 52}" fill="#d4d4d4" font-size="10.5" font-family="ui-monospace,monospace">${esc(cut(n.model, 26))}</text></g>`;
  }
  return `<svg xmlns="http://www.w3.org/2000/svg" width="${width}" height="${height}" viewBox="0 0 ${width} ${height}" font-family="Roboto,system-ui,sans-serif">${edges}${nodes}</svg>`;
}
