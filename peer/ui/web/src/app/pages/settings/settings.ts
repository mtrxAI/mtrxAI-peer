import { Component, computed, effect, inject, input, signal } from '@angular/core';
import { Router } from '@angular/router';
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
import { StatusStore } from '../../core/status.store';
import { Notify } from '../../core/notify';
import { errMsg, get, post, put } from '../../core/api';
import { ChatModel } from '../../core/types';
import { isInsideWindow } from '../../core/format';
import { PageHeader } from '../../shared/page-header';
import { Pill } from '../../shared/pill';

interface PeerSettings {
  auto_approve_run_model_request: boolean;
  auto_approve_inference_connections: boolean;
  allow_unattested_peers: boolean;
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
  enabled: boolean; docker_bin: string; docker_runtime?: string; default_image: string; default_network: string;
  run_as_host_user: boolean; memory_limit: string; cpu_limit: string; pids_limit: number; allowed_mount_roots: string[];
  default_approval: string; max_steps: number; command_timeout_secs: number; default_model?: string; system_prompt_extra?: string;
  relay_addrs: string[]; mcp_servers: unknown[]; skills_dir?: string;
  speech: { stt: Endpoint; tts: Endpoint; share_with_swarm: boolean; use_paired_remotes: boolean; language?: string | null; remote_peers?: unknown[] };
  vision: {
    enabled: boolean; auto_download: boolean; models_dir?: string | null; ort_library?: string | null; detect_model: string; ocr_model: string;
    score_threshold: number; threads: number; endpoint: { url: string; api_key?: string | null }; chat_model?: string | null; text_model?: string | null;
    use_paired_remotes: boolean;
  };
  [key: string]: unknown;
}
interface VisionStatus {
  local_available?: boolean; endpoint?: string | null;
  engine?: {
    supported?: boolean; download_bytes_pending?: number; runtime?: { version?: string; present?: boolean };
    detect?: { name?: string; downloaded?: boolean }; ocr?: { name?: string; downloaded?: boolean };
    detect_models?: { id: string; name: string }[]; ocr_models?: { id: string; name: string }[];
  };
}

/** Agent config keys edited by the form; anything else the peer returns is kept and shown as JSON. */
const AGENT_FORM_KEYS = new Set(['enabled', 'docker_bin', 'docker_runtime', 'default_image', 'default_network', 'run_as_host_user', 'memory_limit',
  'cpu_limit', 'pids_limit', 'allowed_mount_roots', 'default_approval', 'max_steps', 'command_timeout_secs', 'default_model', 'system_prompt_extra',
  'relay_addrs', 'mcp_servers', 'skills_dir', 'speech', 'vision', 'paired_devices', 'remotes']);

const TABS = [
  { id: 'general', label: 'General', icon: 'tune', desktop: false },
  { id: 'network', label: 'Network', icon: 'schedule', desktop: false },
  { id: 'hardware', label: 'Hardware', icon: 'device_thermostat', desktop: true },
  { id: 'agents', label: 'Agents', icon: 'smart_toy', desktop: true },
  { id: 'voice', label: 'Voice', icon: 'mic', desktop: false },
  { id: 'camera', label: 'Camera', icon: 'photo_camera', desktop: true },
];

@Component({
  selector: 'app-settings',
  imports: [FormsModule, MatCardModule, MatButtonModule, MatIconModule, MatTabsModule, MatSlideToggleModule, MatFormFieldModule, MatInputModule,
    MatSelectModule, MatTooltipModule, MatProgressBarModule, PageHeader, Pill],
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
  roots = '';
  relays = '';
  mcp = '[]';
  extra = '{}';
  readonly vision = signal<VisionStatus | null>(null);
  readonly chatModels = signal<ChatModel[]>([]);
  readonly preparing = signal(false);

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
    if (!this.store.mobile) void this.loadVision();
  }

  private setAgent(cfg: AgentConfig) {
    cfg.speech = cfg.speech ?? ({} as AgentConfig['speech']);
    cfg.speech.stt = cfg.speech.stt ?? { url: '', model: '' };
    cfg.speech.tts = cfg.speech.tts ?? { url: '', model: '' };
    cfg.vision = cfg.vision ?? ({} as AgentConfig['vision']);
    cfg.vision.endpoint = cfg.vision.endpoint ?? { url: '' };
    cfg.vision.chat_model = cfg.vision.chat_model ?? '';
    cfg.vision.text_model = cfg.vision.text_model ?? '';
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
      enabled: a.enabled, docker_bin: a.docker_bin, docker_runtime: a.docker_runtime || '', default_image: a.default_image,
      default_network: a.default_network, run_as_host_user: a.run_as_host_user, memory_limit: a.memory_limit, cpu_limit: a.cpu_limit,
      pids_limit: Number(a.pids_limit) || 512, max_steps: Number(a.max_steps) || 40, command_timeout_secs: Number(a.command_timeout_secs) || 300,
      default_approval: a.default_approval, default_model: a.default_model || '', system_prompt_extra: a.system_prompt_extra || '',
      allowed_mount_roots: this.lines(this.roots), relay_addrs: this.lines(this.relays), mcp_servers: mcp, skills_dir: a.skills_dir || '',
    };
    await this.putAgent('agent', body, 'Saved. MCP changes apply to new sessions.');
  }

  async saveVoice() {
    const a = this.agent();
    if (a) await this.putAgent('voice', { speech: a.speech }, 'Voice settings saved');
  }

  async saveCamera() {
    const a = this.agent();
    if (!a) return;
    const v = { ...a.vision, score_threshold: Number(a.vision.score_threshold) || 0.5, threads: Math.max(0, Math.floor(Number(a.vision.threads) || 0)) };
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
    await this.notify.run(() => post('/api/client/vision/prepare'), 'Camera engines ready', 'Download failed');
    this.preparing.set(false);
    void this.loadVision();
  }

  readonly visionSummary = computed(() => {
    const v = this.vision();
    if (!v) return { text: 'Status unavailable', tone: 'neutral' as const };
    if (v.endpoint) return { text: 'External endpoint', tone: 'info' as const };
    if (!v.local_available) return { text: 'Not available on this peer', tone: 'warn' as const };
    const ready = v.engine?.detect?.downloaded && v.engine?.ocr?.downloaded;
    return ready ? { text: 'Engines ready', tone: 'good' as const } : { text: 'Downloaded on first use', tone: 'info' as const };
  });

  hasChatModel(name: string) { return this.chatModels().some((m) => m.name === name); }
  mbOf(bytes?: number) { return bytes ? Math.round(bytes / 1048576) + ' MB' : ''; }
  copy(text?: string | null) { void this.notify.copy(text, 'Copied'); }
}
