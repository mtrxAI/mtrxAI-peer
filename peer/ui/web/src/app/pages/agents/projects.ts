import { Injectable, computed, effect, inject, signal, untracked } from '@angular/core';
import { AgentsState, Mount, ProjectData, Schedule, SessionMeta } from './agents.state';
import { Notify } from '../../core/notify';
import { PortRow, parsePort, portList } from './ports-editor';

/**
 * A project groups agent sessions and scheduled tasks that work on the same folders, and holds the
 * settings every new session in it starts from: folders and their access, sandbox image, network,
 * approvals and the model (or multi-model profile, i.e. one model per task type).
 *
 * They are kept by the peer the agents run on, so a computer and its paired phones show the same
 * ones. Older peers cannot do that: for them this browser keeps the projects, and hands them over
 * once the peer is updated. Sessions and schedules without a project are matched by their folders.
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
  /** MCP servers its sessions use; missing for all enabled ones. The peer applies it to new sessions. */
  mcp_servers?: string[] | null;
  created_at: number;
}

const KEY = 'mtrxai_agent_projects';
export const UNSORTED = '_unsorted';

const EMPTY: ProjectData = { projects: [], sessions: {}, schedules: {} };

/** Projects of older peers, by target. */
function readAll(): Record<string, ProjectData> {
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
  private notify = inject(Notify);
  private all = signal<Record<string, ProjectData>>(readAll());
  /** Open project id, `UNSORTED`, or null for the project list. */
  readonly openId = signal<string | null>(localStorage.getItem(KEY + '_open'));

  private targetKey = computed(() => this.state.target() === 'local' ? 'local' : 'remote:' + this.state.target());
  /** Whether the target keeps the projects itself. */
  readonly onPeer = computed(() => !!this.state.info()?.projects);
  private data = computed<ProjectData>(() => (this.onPeer() ? this.state.projectData() : this.all()[this.targetKey()]) ?? EMPTY);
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
      if (!this.state.info() || (this.onPeer() && !this.state.projectData())) return;
      if (id && id !== UNSORTED && !this.data().projects.some((p) => p.id === id)) this.openId.set(null);
    });
    effect(() => {
      if (this.state.projectData() && this.all()[this.targetKey()]) untracked(() => void this.handOver());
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

  private handing = false;
  private failed = new Set<string>();

  /** Gives the projects this browser kept for the target to the peer, then forgets them here. */
  private async handOver() {
    if (this.handing) return;
    this.handing = true;
    const key = this.targetKey();
    const had = this.all()[key];
    const left: AgentProject[] = [];
    try {
      for (const p of had.projects) {
        if (this.targetKey() !== key) return;
        if (this.failed.has(p.id)) { left.push(p); continue; }
        if (this.state.projectData()?.projects.some((x) => x.id === p.id)) continue;
        try { await this.state.changeProjects('PUT', 'projects/' + p.id, p); }
        catch (e) {
          left.push(p);
          this.failed.add(p.id);
          this.notify.error(e, `Project "${p.name}" could not be moved to ${this.state.targetName()}`);
        }
      }
      const known = (id: string) => this.state.projectData()?.projects.some((p) => p.id === id);
      for (const s of this.state.sessions()) {
        const p = had.sessions[s.id];
        if (this.targetKey() !== key) return;
        if (p && p !== s.project && known(p)) await this.state.changeProjects('PUT', `sessions/${s.id}/project`, { project: p }).catch(() => {});
      }
      for (const t of this.state.schedules()) {
        const p = had.schedules[t.id];
        if (this.targetKey() !== key) return;
        if (p && p !== t.project && known(p)) await this.state.changeProjects('PUT', `schedules/${t.id}/project`, { project: p }).catch(() => {});
      }
      if (this.targetKey() !== key) return;
      if (left.length === had.projects.length && left.length) return;
      const all = structuredClone(this.all());
      if (left.length) all[key] = { ...had, projects: left }; else delete all[key];
      this.keep(all);
    } finally {
      this.handing = false;
    }
  }

  private keep(all: Record<string, ProjectData>) {
    localStorage.setItem(KEY, JSON.stringify(all));
    this.all.set(all);
  }

  private write(mut: (d: ProjectData) => void) {
    const all = structuredClone(this.all());
    const d = all[this.targetKey()] ?? structuredClone(EMPTY);
    mut(d);
    all[this.targetKey()] = d;
    this.keep(all);
  }

  async save(p: AgentProject) {
    if (this.onPeer()) return this.state.changeProjects('PUT', 'projects/' + p.id, p);
    this.write((d) => {
      const i = d.projects.findIndex((x) => x.id === p.id);
      if (i >= 0) d.projects[i] = p; else d.projects.push(p);
    });
  }

  async remove(id: string) {
    if (this.onPeer()) await this.state.changeProjects('DELETE', 'projects/' + id);
    else this.write((d) => {
      d.projects = d.projects.filter((p) => p.id !== id);
      for (const m of [d.sessions, d.schedules]) for (const k of Object.keys(m)) if (m[k] === id) delete m[k];
    });
    if (this.openId() === id) this.openId.set(null);
  }

  // Peers that keep the projects know where a session or schedule was made.
  linkSession(sessionId: string, projectId: string) { if (!this.onPeer()) this.write((d) => { d.sessions[sessionId] = projectId; }); }
  linkSchedule(scheduleId: string, projectId: string) { if (!this.onPeer()) this.write((d) => { d.schedules[scheduleId] = projectId; }); }

  /** Moves a session or schedule to another project, or to none: then its folders decide. */
  async assign(kind: 'session' | 'schedule', id: string, projectId: string | null) {
    if (this.onPeer()) return this.state.changeProjects('PUT', `${kind}s/${id}/project`, { project: projectId });
    this.write((d) => {
      const m = kind === 'session' ? d.sessions : d.schedules;
      m[id] = projectId ?? '';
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
    const moved = this.data().schedules[t.id];
    return this.valid(moved) ?? (moved === '' ? null : this.valid(t.project)) ?? this.byFolders(t.mounts) ?? UNSORTED;
  }

  sessionProject(s: SessionMeta): string {
    const d = this.data();
    const moved = d.sessions[s.id] ?? (s.schedule_id ? d.schedules[s.schedule_id] : undefined);
    return this.valid(moved) ?? (moved === '' ? null : this.valid(s.project)) ?? this.byFolders(s.mounts) ?? UNSORTED;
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

  async importJson(text: string): Promise<number> {
    const list = JSON.parse(text);
    if (!Array.isArray(list)) throw new Error('Expected a JSON array of projects');
    let n = 0;
    for (const p of list) {
      if (!p || typeof p.name !== 'string' || !Array.isArray(p.mounts)) continue;
      await this.save({ network: 'bridge', approval_mode: 'ask_writes', created_at: Math.floor(Date.now() / 1000), ...p, id: p.id || this.newId() });
      n++;
    }
    return n;
  }
}
