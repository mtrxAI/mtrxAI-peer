import { Injectable, computed, effect, inject, signal } from '@angular/core';
import { AgentsState, Mount, Schedule, SessionMeta } from './agents.state';
import { PortRow, parsePort, portList } from './ports-editor';

/**
 * A project groups agent sessions and scheduled tasks that work on the same folders, and holds the
 * settings every new session in it starts from: folders and their access, sandbox image, network,
 * approvals and the model (or multi-model profile, i.e. one model per task type).
 *
 * The peer has no project API yet (see mtrxAI-peer#19), so projects are kept in this browser, per
 * peer the agents run on. Sessions and schedules are linked to a project when created here; others
 * are matched by their folders, so work started elsewhere (phone, schedule, another browser) still
 * lands in the right project.
 */
export interface AgentProject {
  id: string;
  name: string;
  description?: string;
  mounts: Mount[];
  image?: string;
  network: 'bridge' | 'none';
  execution?: 'container' | 'host';
  /** On the computer without its protection. */
  unprotected?: boolean;
  ports?: PortRow[];
  approval_mode: string;
  model?: string;
  multi_model?: string;
  created_at: number;
}

interface TargetData {
  projects: AgentProject[];
  /** session id -> project id */
  sessions: Record<string, string>;
  /** schedule id -> project id */
  schedules: Record<string, string>;
}

const KEY = 'mtrxai_agent_projects';
export const UNSORTED = '_unsorted';

function readAll(): Record<string, TargetData> {
  try { return JSON.parse(localStorage.getItem(KEY) || '{}') || {}; } catch { return {}; }
}

function norm(p: string) { return (p || '').trim().replace(/\\/g, '/').replace(/\/+$/, ''); }
function within(path: string, root: string) {
  const a = norm(path), b = norm(root);
  return !!a && !!b && (a === b || a.startsWith(b + '/'));
}

@Injectable({ providedIn: 'root' })
export class ProjectsStore {
  private state = inject(AgentsState);
  private all = signal<Record<string, TargetData>>(readAll());
  /** Open project id, `UNSORTED`, or null for the project list. */
  readonly openId = signal<string | null>(localStorage.getItem(KEY + '_open'));

  private targetKey = computed(() => this.state.target() === 'local' ? 'local' : 'remote:' + this.state.target());
  private data = computed<TargetData>(() => this.all()[this.targetKey()] ?? { projects: [], sessions: {}, schedules: {} });
  readonly projects = computed(() => this.data().projects.map((p) => this.withSandbox(p)).sort((a, b) => a.name.localeCompare(b.name)));
  readonly open = computed(() => this.projects().find((p) => p.id === this.openId()) ?? null);

  constructor() {
    effect(() => {
      const id = this.openId();
      if (id) localStorage.setItem(KEY + '_open', id); else localStorage.removeItem(KEY + '_open');
    });
    // Switching peers closes a project that does not exist there.
    effect(() => {
      const id = this.openId();
      if (id && id !== UNSORTED && !this.data().projects.some((p) => p.id === id)) this.openId.set(null);
    });
    window.addEventListener('storage', (e) => { if (e.key === KEY) this.all.set(readAll()); });
  }

  /** A session in the container of the project, if it has one. All of them have the same settings. */
  sandboxOf(p: AgentProject): SessionMeta | undefined {
    if (!this.state.info()?.project_sandbox || p.execution === 'host') return undefined;
    return this.state.sessions().find((s) => s.project === p.id && s.execution === 'container');
  }

  /** The container may have been changed elsewhere, for example by an agent that got a new folder. */
  private withSandbox(p: AgentProject): AgentProject {
    const s = this.sandboxOf(p);
    if (!s) return p;
    return {
      ...p,
      mounts: s.mounts.map((m) => ({ host: m.host, container: m.container, mode: m.mode as Mount['mode'] })),
      image: s.image === this.state.info()?.default_image && !p.image ? '' : s.image,
      network: s.network as AgentProject['network'],
      ports: (s.ports ?? []).map(parsePort),
    };
  }

  /** What shapes the container, as the peer takes it. */
  sandboxSettings(p: AgentProject) {
    return {
      image: p.image || undefined,
      network: p.execution === 'host' ? undefined : p.network,
      ports: this.state.info()?.ports ? portList(p.ports, p.execution === 'host') : undefined,
      mounts: p.mounts.filter((m) => m.host.trim()).map((m) => ({ host: m.host.trim(), container: m.container.trim() || undefined, mode: m.mode })),
    };
  }

  private write(mut: (d: TargetData) => void) {
    const all = structuredClone(this.all());
    const d = all[this.targetKey()] ?? { projects: [], sessions: {}, schedules: {} };
    mut(d);
    all[this.targetKey()] = d;
    localStorage.setItem(KEY, JSON.stringify(all));
    this.all.set(all);
  }

  save(p: AgentProject) {
    this.write((d) => {
      const i = d.projects.findIndex((x) => x.id === p.id);
      if (i >= 0) d.projects[i] = p; else d.projects.push(p);
    });
  }

  remove(id: string) {
    this.write((d) => {
      d.projects = d.projects.filter((p) => p.id !== id);
      for (const m of [d.sessions, d.schedules]) for (const k of Object.keys(m)) if (m[k] === id) delete m[k];
    });
    if (this.openId() === id) this.openId.set(null);
  }

  linkSession(sessionId: string, projectId: string) { this.write((d) => { d.sessions[sessionId] = projectId; }); }
  linkSchedule(scheduleId: string, projectId: string) { this.write((d) => { d.schedules[scheduleId] = projectId; }); }

  /** Moves a session or schedule to another project (or back to unsorted). */
  assign(kind: 'session' | 'schedule', id: string, projectId: string | null) {
    this.write((d) => {
      const m = kind === 'session' ? d.sessions : d.schedules;
      if (projectId) m[id] = projectId; else delete m[id];
    });
  }

  private byFolders(mounts?: { host: string }[]): string | null {
    if (!mounts?.length) return null;
    // Most specific project folder wins when projects overlap.
    let best: { id: string; len: number } | null = null;
    for (const p of this.data().projects) {
      for (const pm of p.mounts) {
        if (!pm.host.trim()) continue;
        if (mounts.some((m) => within(m.host, pm.host)) && (!best || norm(pm.host).length > best.len)) best = { id: p.id, len: norm(pm.host).length };
      }
    }
    return best?.id ?? null;
  }

  private valid(id?: string) { return id && this.data().projects.some((p) => p.id === id) ? id : null; }

  scheduleProject(t: Schedule): string {
    return this.valid(this.data().schedules[t.id]) ?? this.byFolders(t.mounts) ?? UNSORTED;
  }

  sessionProject(s: SessionMeta): string {
    const d = this.data();
    const viaSchedule = s.schedule_id ? this.valid(d.schedules[s.schedule_id]) : null;
    return this.valid(d.sessions[s.id]) ?? this.valid(s.project) ?? viaSchedule ?? this.byFolders(s.mounts) ?? UNSORTED;
  }

  readonly sessionsByProject = computed(() => {
    const out = new Map<string, SessionMeta[]>();
    for (const s of this.state.sessions()) {
      const id = this.sessionProject(s);
      out.set(id, [...(out.get(id) ?? []), s]);
    }
    return out;
  });

  readonly schedulesByProject = computed(() => {
    const out = new Map<string, Schedule[]>();
    for (const t of this.state.schedules()) {
      const id = this.scheduleProject(t);
      out.set(id, [...(out.get(id) ?? []), t]);
    }
    return out;
  });

  /** Fields for POST /agent/sessions and /agent/schedules taken from the project. */
  sessionDefaults(p: AgentProject): Record<string, unknown> {
    return {
      ...this.sandboxSettings(p),
      project: p.id,
      model: p.model || undefined,
      multi_model: p.multi_model || undefined,
      approval_mode: p.approval_mode,
      execution: p.execution,
      unprotected: (p.execution === 'host' && p.unprotected && this.state.mayUnprotect()) || undefined,
    };
  }

  newId() { return 'p' + Date.now().toString(36) + Math.random().toString(36).slice(2, 6); }

  exportJson(): string { return JSON.stringify(this.data().projects, null, 2); }

  importJson(text: string): number {
    const list = JSON.parse(text);
    if (!Array.isArray(list)) throw new Error('Expected a JSON array of projects');
    let n = 0;
    this.write((d) => {
      for (const p of list) {
        if (!p || typeof p.name !== 'string' || !Array.isArray(p.mounts)) continue;
        const proj: AgentProject = { network: 'bridge', approval_mode: 'ask_writes', created_at: Math.floor(Date.now() / 1000), ...p, id: p.id || this.newId() };
        const i = d.projects.findIndex((x) => x.id === proj.id);
        if (i >= 0) d.projects[i] = proj; else d.projects.push(proj);
        n++;
      }
    });
    return n;
  }
}
