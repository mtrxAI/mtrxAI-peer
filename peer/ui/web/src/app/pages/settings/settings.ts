import { Component, computed, effect, inject, input, signal } from '@angular/core';
import { Router, RouterLink } from '@angular/router';
import { FormsModule } from '@angular/forms';
import { MatCardModule } from '@angular/material/card';
import { MatButtonModule } from '@angular/material/button';
import { MatIconModule } from '@angular/material/icon';
import { MatTabsModule } from '@angular/material/tabs';
import { MatSlideToggleModule } from '@angular/material/slide-toggle';
import { MatFormFieldModule } from '@angular/material/form-field';
import { MatInputModule } from '@angular/material/input';
import { MatSelectModule } from '@angular/material/select';
import { MatTooltipModule } from '@angular/material/tooltip';
import { MatProgressBarModule } from '@angular/material/progress-bar';
import { MatButtonToggleModule } from '@angular/material/button-toggle';
import { StatusStore } from '../../core/status.store';
import { Notify } from '../../core/notify';
import { del, errMsg, get, post, put } from '../../core/api';
import { ChatModel } from '../../core/types';
import { isInsideWindow } from '../../core/format';
import { PageHeader } from '../../shared/page-header';
import { Pill } from '../../shared/pill';
import { ContainerRuntimeCard } from './container-runtime';
import { WhereItRuns } from './where-it-runs';

interface PeerSettings {
  auto_approve_run_model_request: boolean;
  auto_approve_inference_connections: boolean;
  allow_unattested_peers: boolean;
  web_search_enabled: boolean;
  web_search_key_set: boolean;
  web_search_allowed: boolean;
  ollama_tls_insecure: boolean;
  default_num_predict: number | null;
  default_num_ctx: number | null;
  default_schedule_enabled: boolean | null;
  default_schedule_start: string | null;
  default_schedule_end: string | null;
  gpu_thermal_guard_enabled: boolean | null;
  gpu_thermal_threshold_c: number | null;
  gpu_thermal_duration_secs: number | null;
  gpu_thermal_cooldown_c: number | null;
  gpu_thermal_auto_resume: boolean | null;
}

interface Endpoint { url: string; model: string; api_key?: string | null; voice?: string | null; }
interface AgentConfig {
  enabled: boolean; protect_computer?: boolean; git_repositories?: string[]; self_configuration?: boolean; preference_embeddings?: boolean; docker_runtime?: string; default_image: string; default_network: string;
  run_as_host_user: boolean; memory_limit: string; cpu_limit: string; pids_limit: number; allowed_mount_roots: string[];
  default_approval: string; max_steps: number; command_timeout_secs: number; default_model?: string; system_prompt_extra?: string;
  lobby_relay?: boolean; relay_addrs: string[]; mcp_servers: unknown[]; skills_dir?: string;
  speech: { stt: Endpoint; tts: Endpoint; share_with_swarm: boolean; use_paired_remotes: boolean; language?: string | null; remote_peers?: unknown[] };
  vision: {
    enabled: boolean; auto_download: boolean; models_dir?: string | null; ort_library?: string | null; detect_model: string; ocr_model: string;
    score_threshold: number; threads: number; endpoint: { url: string; api_key?: string | null }; chat_model?: string | null; text_model?: string | null;
    use_paired_remotes: boolean; accelerator?: string; gpu_device?: number;
  };
  [key: string]: unknown;
}
interface VisionModel {
  id: string; name: string; bytes?: number; downloaded?: boolean; fit?: 'cpu' | 'gpu' | 'any'; custom?: boolean;
  license?: string; languages?: string; format?: string; classes?: number;
}
interface VisionStatus {
  local_available?: boolean; endpoint?: string | boolean | null;
  engine?: {
    compiled?: boolean; supported?: boolean; download_bytes_pending?: number; downloads_pending?: { what: string; bytes: number }[];
    progress?: { what: string; done: number; total: number; percent: number } | null; download_error?: string | null;
    runtime?: { version?: string; present?: boolean; flavor?: string; loaded?: boolean; loaded_flavor?: string | null };
    accelerator?: {
      choice: string; flavor: string; providers: string[]; note?: string | null; gpus?: { nvidia: boolean; names: string[] };
      restart_required?: boolean; notes?: string[];
    };
    detect?: { id?: string; name?: string; downloaded?: boolean; device?: string | null };
    ocr?: { id?: string; name?: string; downloaded?: boolean; device?: string | null };
    detect_models?: VisionModel[]; ocr_models?: VisionModel[];
  };
}

/** `vision.accelerator` choices, in the order shown. */
const ACCELERATORS = [
  { id: 'auto', label: 'Automatic (recommended)', hint: 'Uses the GPU when there is one: DirectML on Windows, CUDA on Linux with NVIDIA, CoreML on Mac.' },
  { id: 'cpu', label: 'CPU only', hint: 'Smallest download; fine for the int8 models.' },
  { id: 'cuda', label: 'NVIDIA CUDA', hint: 'Linux and Windows. The CUDA libraries are downloaded on Linux if missing; Windows needs CUDA 12 and cuDNN 9.' },
  { id: 'directml', label: 'DirectML (Windows, any GPU)', hint: 'NVIDIA, AMD, Intel or Qualcomm GPUs on Windows, nothing to install.' },
  { id: 'coreml', label: 'Apple CoreML (Mac)', hint: 'GPU and Neural Engine on Apple silicon.' },
  { id: 'rocm', label: 'AMD ROCm (custom runtime)', hint: 'Needs an ONNX Runtime library built with ROCm: set its path below.' },
  { id: 'migraphx', label: 'AMD MIGraphX (custom runtime)', hint: 'Needs an ONNX Runtime library built with MIGraphX: set its path below.' },
  { id: 'openvino', label: 'Intel OpenVINO (custom runtime)', hint: 'Needs an ONNX Runtime library built with OpenVINO: set its path below.' },
];

/** The import form. */
interface ImportForm {
  kind: 'detect' | 'ocr'; source: 'file' | 'url'; name: string; file: File | null; url: string; labels: string;
  input: number | null; format: '' | 'detr' | 'yolo'; preprocess: '' | 'imagenet' | 'unit';
  dictFile: File | null; dictText: string; detFile: File | null; languages: string; license: string;
}
const emptyImport = (): ImportForm => ({
  kind: 'detect', source: 'file', name: '', file: null, url: '', labels: '', input: null, format: '', preprocess: '',
  dictFile: null, dictText: '', detFile: null, languages: '', license: '',
});

/** Agent config keys edited by the form; anything else the peer returns is kept and shown as JSON. */
const AGENT_FORM_KEYS = new Set(['enabled', 'protect_computer', 'git_repositories', 'self_configuration', 'preference_embeddings', 'docker_bin', 'container_engine', 'docker_runtime', 'default_image', 'default_network', 'run_as_host_user', 'memory_limit',
  'cpu_limit', 'pids_limit', 'allowed_mount_roots', 'default_approval', 'max_steps', 'command_timeout_secs', 'default_model', 'system_prompt_extra',
  'lobby_relay', 'relay_addrs', 'mcp_servers', 'skills_dir', 'speech', 'vision', 'inference', 'keep_awake', 'paired_devices', 'remotes']);

const TABS = [
  { id: 'general', label: 'General', icon: 'tune', desktop: false },
  { id: 'where', label: 'Where it runs', icon: 'lock', desktop: false },
  { id: 'network', label: 'Network', icon: 'schedule', desktop: false },
  { id: 'hardware', label: 'Hardware', icon: 'device_thermostat', desktop: true },
  { id: 'agents', label: 'Agents', icon: 'smart_toy', desktop: true },
  { id: 'voice', label: 'Voice', icon: 'mic', desktop: false },
  { id: 'camera', label: 'Camera', icon: 'photo_camera', desktop: true },
];

interface SpeechStatus {
  /** Where this peer turns speech into text; `server` names an icell. */
  stt?: { server: string | null; url: string; model: string; automatic: boolean } | null;
  cell_lacks_speech_model?: boolean;
}

@Component({
  selector: 'app-settings',
  imports: [FormsModule, RouterLink, MatCardModule, MatButtonModule, MatIconModule, MatTabsModule, MatSlideToggleModule, MatFormFieldModule, MatInputModule,
    MatSelectModule, MatTooltipModule, MatProgressBarModule, MatButtonToggleModule, PageHeader, Pill, ContainerRuntimeCard, WhereItRuns],
  templateUrl: './settings.html',
  styleUrl: './settings.scss',
})
export class SettingsPage {
  readonly store = inject(StatusStore);
  private notify = inject(Notify);
  private router = inject(Router);
  readonly tab = input<string>();
  readonly tabs = TABS.filter((t) => !(this.store.mobile && t.desktop));
  readonly index = computed(() => Math.max(0, this.tabs.findIndex((t) => t.id === this.tab())));

  readonly s = signal<PeerSettings | null>(null);
  readonly sError = signal('');
  readonly saving = signal('');

  readonly agent = signal<AgentConfig | null>(null);
  readonly agentError = signal('');
  readonly extraKeys = signal<string[]>([]);
  /** Phones run agents by other rules: there is nothing to switch. */
  readonly onPhone = signal(false);
  readonly protectionError = signal('');
  exaKey = '';
  roots = '';
  gitRepos = '';
  relays = '';
  mcp = '[]';
  extra = '{}';
  readonly vision = signal<VisionStatus | null>(null);
  readonly chatModels = signal<ChatModel[]>([]);
  readonly preparing = signal(false);
  readonly accelerators = ACCELERATORS;
  readonly importing = signal(false);
  readonly importOpen = signal(false);
  readonly uploadPct = signal<number | null>(null);
  readonly showAdvanced = signal(false);
  imp: ImportForm = emptyImport();
  private pollTimer: ReturnType<typeof setTimeout> | null = null;

  private agentLoaded = false;

  constructor() {
    void this.loadSettings();
    effect(() => {
      const id = this.tabs[this.index()]?.id;
      if ((id === 'agents' || id === 'voice' || id === 'camera') && !this.agentLoaded) {
        this.agentLoaded = true;
        void this.loadAgent();
      }
    });
  }

  selectTab(i: number) {
    void this.router.navigate([], { queryParams: { tab: this.tabs[i]?.id }, replaceUrl: true });
  }

  // ---------------------------------------------------------------- peer settings
  async loadSettings() {
    try {
      const d = await get<PeerSettings>('/api/client/settings');
      this.s.set({
        ...d,
        default_schedule_enabled: d.default_schedule_enabled ?? false,
        default_schedule_start: d.default_schedule_start || '09:00',
        default_schedule_end: d.default_schedule_end || '18:00',
        gpu_thermal_guard_enabled: d.gpu_thermal_guard_enabled ?? true,
        gpu_thermal_threshold_c: d.gpu_thermal_threshold_c ?? 85,
        gpu_thermal_duration_secs: d.gpu_thermal_duration_secs ?? 60,
        gpu_thermal_cooldown_c: d.gpu_thermal_cooldown_c ?? 75,
        gpu_thermal_auto_resume: d.gpu_thermal_auto_resume ?? true,
      });
      this.sError.set('');
    } catch (e) {
      this.sError.set(errMsg(e));
    }
  }

  /** Toggles save immediately, like the rest of the dashboard. */
  async toggle(key: keyof PeerSettings, value: boolean) {
    const s = this.s();
    if (!s) return;
    const before = s[key];
    (s as any)[key] = value;
    const ok = await this.notify.run(() => this.store.saveSettings({ [key]: value }), 'Saved');
    if (!ok) { (s as any)[key] = before; this.s.set({ ...s }); }
  }

  async saveLlmDefaults() {
    const s = this.s()!;
    const num = (v: unknown) => { const n = Number(v); return Number.isFinite(n) && n > 0 ? Math.floor(n) : null; };
    await this.saveGroup('llm', {
      default_num_ctx: num(s.default_num_ctx), default_num_predict: num(s.default_num_predict), ollama_tls_insecure: s.ollama_tls_insecure,
    });
  }

  async saveExaKey(key: string) {
    await this.saveGroup('exa', { web_search_key: key });
    this.exaKey = '';
  }

  async saveSchedule() {
    const s = this.s()!;
    await this.saveGroup('schedule', {
      default_schedule_enabled: !!s.default_schedule_enabled, default_schedule_start: s.default_schedule_start, default_schedule_end: s.default_schedule_end,
    });
  }

  async saveThermal() {
    const s = this.s()!;
    if (Number(s.gpu_thermal_cooldown_c) >= Number(s.gpu_thermal_threshold_c)) {
      this.notify.error('The resume temperature must be below the pause temperature');
      return;
    }
    await this.saveGroup('thermal', {
      gpu_thermal_guard_enabled: !!s.gpu_thermal_guard_enabled,
      gpu_thermal_threshold_c: Number(s.gpu_thermal_threshold_c) || 85,
      gpu_thermal_duration_secs: Number(s.gpu_thermal_duration_secs) || 60,
      gpu_thermal_cooldown_c: Number(s.gpu_thermal_cooldown_c) || 75,
      gpu_thermal_auto_resume: !!s.gpu_thermal_auto_resume,
    });
  }

  private async saveGroup(id: string, body: Record<string, unknown>) {
    this.saving.set(id);
    await this.notify.run(async () => {
      const d = await this.store.saveSettings(body);
      const s = this.s();
      if (s) this.s.set({ ...s, ...(d as Partial<PeerSettings>) });
    }, 'Saved');
    this.saving.set('');
  }

  readonly insideWindow = computed(() => {
    const s = this.s();
    return s ? isInsideWindow(s.default_schedule_start || '00:00', s.default_schedule_end || '00:00') : true;
  });

  // ---------------------------------------------------------------- agent harness config
  async loadAgent() {
    try {
      const cfg = await get<AgentConfig>('/api/client/agent/config');
      this.setAgent(cfg);
      this.agentError.set('');
    } catch (e) {
      this.agentError.set(errMsg(e));
    }
    void get<{ models?: ChatModel[] }>('/api/client/chat/models').then((d) => this.chatModels.set(d.models ?? [])).catch(() => {});
    void get<{ execution?: { container_supported?: boolean; host_protection_error?: string | null } }>('/api/client/agent/info').then((i) => {
      this.onPhone.set(this.store.mobile && i.execution?.container_supported === false);
      this.protectionError.set(i.execution?.host_protection_error ?? '');
    }).catch(() => {});
    void this.loadStt();
    if (!this.store.mobile) void this.loadVision();
  }

  private readonly stt = signal<SpeechStatus | null>(null);
  private async loadStt() {
    try { this.stt.set(await get<SpeechStatus>('/api/client/speech/status')); } catch { this.stt.set(null); }
  }

  readonly sttNote = computed(() => {
    const s = this.stt();
    if (s?.stt?.automatic) return `Your ${s.stt.server} turns speech into text with ${s.stt.model}. Set a server here only to use another one.`;
    if (s?.stt?.server && s.stt.model) return `This is your ${s.stt.server}. It turns speech into text with ${s.stt.model}.`;
    if (s?.stt?.server || s?.cell_lacks_speech_model) return 'Your icell has no model that understands speech. Download one in Models, such as ggml-org/Qwen3-ASR-0.6B-GGUF; it is then used by itself. Needs icell 0.7.1 or later.';
    return 'Leave the server empty to use your icell, when it has a model that understands speech.';
  });

  private setAgent(cfg: AgentConfig) {
    cfg.speech = cfg.speech ?? ({} as AgentConfig['speech']);
    cfg.speech.stt = cfg.speech.stt ?? { url: '', model: '' };
    cfg.speech.tts = cfg.speech.tts ?? { url: '', model: '' };
    cfg.vision = cfg.vision ?? ({} as AgentConfig['vision']);
    cfg.vision.endpoint = cfg.vision.endpoint ?? { url: '' };
    cfg.vision.chat_model = cfg.vision.chat_model ?? '';
    cfg.vision.text_model = cfg.vision.text_model ?? '';
    this.gitRepos = (cfg.git_repositories ?? []).join('\n');
    this.roots = (cfg.allowed_mount_roots ?? []).join('\n');
    this.relays = (cfg.relay_addrs ?? []).join('\n');
    this.mcp = JSON.stringify(cfg.mcp_servers ?? [], null, 2);
    const extra: Record<string, unknown> = {};
    for (const [k, v] of Object.entries(cfg)) if (!AGENT_FORM_KEYS.has(k)) extra[k] = v;
    this.extraKeys.set(Object.keys(extra));
    this.extra = JSON.stringify(extra, null, 2);
    this.agent.set(cfg);
  }

  async loadVision() {
    try { this.vision.set(await get<VisionStatus>('/api/client/vision/status')); } catch { this.vision.set(null); }
    // Follow background downloads (first use, Prepare) until they finish.
    if (this.pollTimer) clearTimeout(this.pollTimer);
    this.pollTimer = null;
    if (this.vision()?.engine?.progress || this.preparing()) this.pollTimer = setTimeout(() => void this.loadVision(), 1500);
  }

  private lines(text: string) { return text.split('\n').map((x) => x.trim()).filter(Boolean); }

  async saveAgent() {
    const a = this.agent();
    if (!a) return;
    let mcp: unknown;
    let extra: Record<string, unknown> = {};
    try {
      mcp = JSON.parse(this.mcp || '[]');
      if (!Array.isArray(mcp)) throw new Error('must be a JSON array');
    } catch (e) { this.notify.error(e, 'MCP servers'); return; }
    if (this.extraKeys().length) {
      try {
        extra = JSON.parse(this.extra || '{}');
        if (!extra || typeof extra !== 'object' || Array.isArray(extra)) throw new Error('must be a JSON object');
      } catch (e) { this.notify.error(e, 'Other options'); return; }
    }
    const body = {
      ...extra,
      enabled: a.enabled, protect_computer: a.protect_computer !== false, self_configuration: a.self_configuration !== false, preference_embeddings: !!a.preference_embeddings, docker_runtime: a.docker_runtime || '', default_image: a.default_image,
      default_network: a.default_network, run_as_host_user: a.run_as_host_user, memory_limit: a.memory_limit, cpu_limit: a.cpu_limit,
      pids_limit: Number(a.pids_limit) || 512, max_steps: Number(a.max_steps) || 40, command_timeout_secs: Number(a.command_timeout_secs) || 300,
      default_approval: a.default_approval, default_model: a.default_model || '', system_prompt_extra: a.system_prompt_extra || '',
      git_repositories: this.lines(this.gitRepos), allowed_mount_roots: this.lines(this.roots), lobby_relay: a.lobby_relay !== false, relay_addrs: this.lines(this.relays), mcp_servers: mcp, skills_dir: a.skills_dir || '',
    };
    await this.putAgent('agent', body, 'Saved. MCP changes apply to new sessions.');
  }

  async saveVoice() {
    const a = this.agent();
    if (a) await this.putAgent('voice', { speech: a.speech }, 'Voice settings saved');
    void this.loadStt();
  }

  async saveCamera() {
    const a = this.agent();
    if (!a) return;
    const v = {
      ...a.vision, score_threshold: Number(a.vision.score_threshold) || 0.5, threads: Math.max(0, Math.floor(Number(a.vision.threads) || 0)),
      accelerator: a.vision.accelerator || 'auto', gpu_device: Math.max(0, Math.floor(Number(a.vision.gpu_device) || 0)),
      ort_library: (a.vision.ort_library || '').trim() || null,
    };
    await this.putAgent('camera', { vision: v }, 'Camera settings saved');
    void this.loadVision();
  }

  private async putAgent(id: string, body: Record<string, unknown>, okMsg: string) {
    this.saving.set(id);
    await this.notify.run(async () => this.setAgent(await put<AgentConfig>('/api/client/agent/config', body)), okMsg);
    this.saving.set('');
  }

  async prepareVision() {
    this.preparing.set(true);
    void this.loadVision();
    await this.notify.run(() => post('/api/client/vision/prepare'), 'Camera engines ready', 'Download failed');
    this.preparing.set(false);
    void this.loadVision();
  }

  accelHint(id?: string) { return ACCELERATORS.find((x) => x.id === (id || 'auto'))?.hint ?? ''; }

  /** Where the engines run now (or will run once loaded). */
  readonly runsOn = computed(() => {
    const e = this.vision()?.engine;
    const acc = e?.accelerator;
    if (!e || !acc) return '';
    const active = [e.detect?.device, e.ocr?.device].filter((d): d is string => !!d);
    const gpu = acc.gpus?.names?.length ? ` (${acc.gpus.names.join(', ')})` : '';
    if (active.length) return [...new Set(active)].join(' + ') + (active.some((d) => d !== 'CPU') ? gpu : '');
    if (acc.providers.length) return `${acc.providers[0]}${gpu}, falls back to CPU · loads on first use`;
    return 'CPU';
  });

  modelLabel(m: VisionModel) {
    const tags = [this.mbOf(m.bytes), m.fit === 'gpu' ? 'best on GPU' : m.fit === 'cpu' ? 'fast on CPU' : '', m.custom ? 'imported' : '', m.downloaded ? 'downloaded' : '']
      .filter(Boolean);
    return `${m.name}${tags.length ? ' · ' + tags.join(' · ') : ''}`;
  }

  readonly storedModels = computed(() => {
    const e = this.vision()?.engine;
    const all = [
      ...(e?.detect_models ?? []).map((m) => ({ ...m, task: 'Detection' })),
      ...(e?.ocr_models ?? []).map((m) => ({ ...m, task: 'Text reading' })),
    ];
    return all.filter((m) => m.custom || m.downloaded);
  });

  inUse(id: string) {
    const v = this.agent()?.vision;
    return !!v && (v.detect_model === id || v.ocr_model === id);
  }

  async deleteModel(m: VisionModel) {
    const ok = await this.notify.confirm(m.custom
      ? { title: `Remove ${m.name}?`, message: 'The imported model and its files are deleted from this computer.', confirm: 'Remove', danger: true }
      : { title: `Delete the files of ${m.name}?`, message: 'They are downloaded again when the model is used.', confirm: 'Delete', danger: true });
    if (!ok) return;
    await this.notify.run(async () => {
      const r = await del<{ status?: VisionStatus }>(`/api/client/vision/models/${encodeURIComponent(m.id)}`);
      if (r.status) this.vision.set(r.status);
    }, m.custom ? 'Model removed' : 'Files deleted');
  }

  openImport(kind: 'detect' | 'ocr') {
    this.imp = { ...emptyImport(), kind };
    this.importOpen.set(true);
  }

  pickFile(ev: Event, field: 'file' | 'dictFile' | 'detFile') {
    const f = (ev.target as HTMLInputElement).files?.[0] ?? null;
    this.imp[field] = f;
    if (field === 'file' && f && !this.imp.name) this.imp.name = f.name.replace(/\.onnx$/i, '');
  }

  /** Stream a file to the peer; returns its upload id. */
  private upload(file: File): Promise<string> {
    return new Promise((resolve, reject) => {
      const xhr = new XMLHttpRequest();
      xhr.open('PUT', '/api/client/vision/uploads');
      xhr.upload.onprogress = (e) => { if (e.lengthComputable) this.uploadPct.set(Math.round((e.loaded / e.total) * 100)); };
      xhr.onload = () => {
        try {
          const body = JSON.parse(xhr.responseText || '{}');
          if (xhr.status >= 200 && xhr.status < 300 && body.upload_id) resolve(body.upload_id);
          else reject(new Error(body.error || `Upload failed (${xhr.status})`));
        } catch { reject(new Error(`Upload failed (${xhr.status})`)); }
      };
      xhr.onerror = () => reject(new Error('Upload failed: connection lost'));
      xhr.send(file);
    });
  }

  async importModel() {
    const f = this.imp;
    if (!f.name.trim()) { this.notify.error(new Error('Give the model a name'), 'Import'); return; }
    if (f.source === 'file' ? !f.file : !f.url.trim()) { this.notify.error(new Error('Choose the .onnx file or paste its link'), 'Import'); return; }
    if (f.kind === 'ocr' && !f.dictFile && !f.dictText.trim()) { this.notify.error(new Error('A text recognizer needs its character dictionary'), 'Import'); return; }
    this.importing.set(true);
    const ok = await this.notify.run(async () => {
      const model = f.source === 'file' ? { upload_id: await this.upload(f.file!) } : { url: f.url.trim() };
      this.uploadPct.set(null);
      const body: Record<string, unknown> = { kind: f.kind, name: f.name.trim(), model, license: f.license.trim() || undefined };
      if (f.kind === 'detect') {
        if (f.labels.trim()) body['labels_text'] = f.labels;
        if (f.input) body['input'] = Number(f.input);
        if (f.format) body['format'] = f.format;
        if (f.preprocess) body['preprocess'] = f.preprocess;
      } else {
        if (f.dictText.trim()) body['dict_text'] = f.dictText;
        else if (f.dictFile) body['dict_text'] = await f.dictFile.text();
        if (f.detFile) body['det'] = { upload_id: await this.upload(f.detFile) };
        if (f.languages.trim()) body['languages'] = f.languages.trim();
      }
      const r = await post<{ model: { id: string }; status?: VisionStatus }>('/api/client/vision/models', body);
      if (r.status) this.vision.set(r.status);
      // Select the new model right away (saved with the other camera settings).
      const a = this.agent();
      if (a) { if (f.kind === 'detect') a.vision.detect_model = r.model.id; else a.vision.ocr_model = r.model.id; }
      return true;
    }, 'Model imported', 'Import failed');
    this.uploadPct.set(null);
    this.importing.set(false);
    if (ok) { this.importOpen.set(false); await this.saveCamera(); }
  }

  readonly visionSummary = computed(() => {
    const v = this.vision();
    if (!v) return { text: 'Status unavailable', tone: 'neutral' as const };
    if (v.endpoint) return { text: 'External endpoint', tone: 'info' as const };
    if (!v.local_available) return { text: 'Not available on this peer', tone: 'warn' as const };
    if (v.engine?.progress) return { text: `Downloading… ${v.engine.progress.percent}%`, tone: 'info' as const };
    if (v.engine?.accelerator?.restart_required) return { text: 'Restart to apply', tone: 'warn' as const };
    const ready = v.engine?.detect?.downloaded && v.engine?.ocr?.downloaded;
    return ready ? { text: 'Engines ready', tone: 'good' as const } : { text: 'Downloaded on first use', tone: 'info' as const };
  });

  hasChatModel(name: string) { return this.chatModels().some((m) => m.name === name); }
  mbOf(bytes?: number) { return !bytes ? '' : bytes >= 1e9 ? (bytes / 1073741824).toFixed(1) + ' GB' : Math.max(1, Math.round(bytes / 1048576)) + ' MB'; }
  copy(text?: string | null) { void this.notify.copy(text, 'Copied'); }
}
