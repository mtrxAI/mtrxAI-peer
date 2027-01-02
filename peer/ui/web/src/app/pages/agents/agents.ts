import { Component, ElementRef, OnDestroy, OnInit, afterRenderEffect, computed, inject, signal, viewChild } from '@angular/core';
import { FormsModule } from '@angular/forms';
import { RouterLink } from '@angular/router';
import { DomSanitizer } from '@angular/platform-browser';
import { MatDialog } from '@angular/material/dialog';
import { MatTabsModule } from '@angular/material/tabs';
import { MatButtonModule } from '@angular/material/button';
import { MatIconModule } from '@angular/material/icon';
import { MatSelectModule } from '@angular/material/select';
import { MatFormFieldModule } from '@angular/material/form-field';
import { MatInputModule } from '@angular/material/input';
import { MatCheckboxModule } from '@angular/material/checkbox';
import { MatSlideToggleModule } from '@angular/material/slide-toggle';
import { MatTooltipModule } from '@angular/material/tooltip';
import { MatProgressBarModule } from '@angular/material/progress-bar';
import { MatCardModule } from '@angular/material/card';
import { MatButtonToggleModule } from '@angular/material/button-toggle';
import { MatMenuModule } from '@angular/material/menu';
import qrcode from 'qrcode-generator';
import {
  AgentsState, Item, Mount, PlanNode, STATUS_LABEL, TASK_STATUS, Schedule, SessionMeta, blankMount, findTask, planLeaves, planSvg, scheduleText,
  subtreeIds, mcpServer, toolDetail, toolIcon, toolSummary,
} from './agents.state';
import { NewSessionDialog } from './new-session-dialog';
import { ProjectDialog } from './project-dialog';
import { AgentProject, ProjectsStore, UNSORTED } from './projects';
import { KeepAwakeCard, KeepAwakeStrip } from './keep-awake';
import { MountsEditor } from './mounts-editor';
import { ModelPicker } from '../chat/model-picker';
import { PortsDialog, parsePort } from './ports-editor';
import { MarkdownPipe } from '../../shared/markdown';
import { AttachButton, FileChips, FileDrop } from '../../shared/attachments';
import { StopButton } from '../../shared/stop-button';
import { EmptyState } from '../../shared/empty-state';
import { Pill } from '../../shared/pill';
import { PageHeader } from '../../shared/page-header';
import { Notify } from '../../core/notify';
import { errMsg } from '../../core/api';
import { formatDateTime, Tone } from '../../core/format';

@Component({
  selector: 'app-agents',
  imports: [FormsModule, RouterLink, MatTabsModule, MatButtonModule, MatIconModule, MatSelectModule, MatFormFieldModule, MatInputModule, MatCheckboxModule,
    MatSlideToggleModule, MatTooltipModule, MatProgressBarModule, MatCardModule, MatButtonToggleModule, MatMenuModule, MarkdownPipe, EmptyState, Pill, PageHeader, MountsEditor, KeepAwakeCard, KeepAwakeStrip, AttachButton, StopButton, FileChips, FileDrop, ModelPicker],
  templateUrl: './agents.html',
  styleUrl: './agents.scss',
})
export class AgentsPage implements OnInit, OnDestroy {
  readonly state = inject(AgentsState);
  private dialog = inject(MatDialog);
  private notify = inject(Notify);
  private san = inject(DomSanitizer);
  readonly scroller = viewChild<ElementRef<HTMLElement>>('scroller');
  private readonly todoList = viewChild<ElementRef<HTMLElement>>('todoList');
  readonly projects = inject(ProjectsStore);
  readonly UNSORTED = UNSORTED;
  /** Top level: 0 = projects, 1 = devices. Inside a project: 0 = sessions, 1 = schedules. */
  readonly topTab = signal(0);
  readonly projTab = signal(0);
  readonly input = this.state.input;
  readonly showTodos = signal(true);
  readonly showPlan = signal(true);
  readonly selectedTask = signal<string | null>(null);
  readonly taskFilter = signal<string[] | null>(null);
  statusLabel = (s: string) => STATUS_LABEL[s] || s || '';
  taskStatus = (s: string) => TASK_STATUS[s] || s;
  summary = toolSummary;
  detail = toolDetail;
  mcpServer = mcpServer;
  ticon = toolIcon;
  when = formatDateTime;
  schedText = scheduleText;

  // schedules form
  sched = { name: '', prompt: '', kind: 'daily', time: '08:00', every_minutes: 60, days: [1, 2, 3, 4, 5], at: '', reuse_session: false, approval_mode: 'auto', multi_model: '', model: '' };
  schedMounts: Mount[] = [blankMount(0)];
  readonly days = ['Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat', 'Sun'];

  // pairing
  pairName = '';
  pasteCode = '';
  readonly pairCode = signal('');
  readonly pairQr = signal('');
  readonly pairMsg = signal('');
  readonly scanning = signal(false);
  readonly scanVideo = viewChild<ElementRef<HTMLVideoElement>>('scanVideo');
  private scanStream: MediaStream | null = null;
  private scanTimer: ReturnType<typeof setInterval> | null = null;

  readonly plan = computed(() => this.state.currentPlan());
  readonly planHtml = computed(() => this.san.bypassSecurityTrustHtml(planSvg(this.plan(), this.selectedTask())));
  readonly planProgress = computed(() => {
    const leaves = planLeaves(this.plan()).filter((n) => n.depth > 0);
    return leaves.filter((n) => n.status === 'done').length + '/' + leaves.length;
  });
  readonly task = computed(() => {
    const id = this.selectedTask();
    for (const p of this.state.plans()) { const f = findTask(p, id); if (f) return f; }
    return null;
  });
  readonly rows = computed(() => {
    const f = this.taskFilter();
    let prev: string | null = null;
    const out: { it: Item; tag: PlanNode | null }[] = [];
    for (const it of this.state.items()) {
      if (f && !(it.task_id && f.includes(it.task_id))) continue;
      let tag: PlanNode | null = null;
      if (it.task_id && it.task_id !== prev) for (const p of this.state.plans()) { tag = findTask(p, it.task_id); if (tag) break; }
      if (it.task_id || it.kind === 'user' || (it.kind === 'assistant' && !it.task_id)) prev = it.task_id || null;
      out.push({ it, tag });
    }
    return out;
  });
  readonly ctxSummary = computed(() => {
    const c = this.state.ctx();
    if (!c) return '';
    const parts: string[] = [];
    if (c.skills?.length) parts.push(c.skills.length + ' skill(s)');
    if (c.mcp_tools?.length) parts.push(c.mcp_tools.length + ' MCP tool(s)');
    if (c.instructions) parts.push('AGENTS.md');
    return parts.join(' · ');
  });
  readonly doneTodos = computed(() => this.state.todos().filter((t) => t.status === 'completed').length);

  constructor() {
    // A long list scrolls: keep the task being worked on, or else the next one, in view.
    afterRenderEffect(() => {
      const todos = this.state.todos();
      const ul = this.todoList()?.nativeElement;
      if (!ul) return;
      const active = todos.findIndex((t) => t.status === 'in_progress');
      const at = active >= 0 ? active : todos.findIndex((t) => t.status !== 'completed');
      const li = ul.children[at < 0 ? todos.length - 1 : at] as HTMLElement | undefined;
      if (li) ul.scrollTop = li.offsetTop - (ul.clientHeight - li.offsetHeight) / 2;
    });
  }

  async ngOnInit() {
    this.state.onEvent = () => this.autoScroll();
    await this.state.init();
    this.state.setActive(true);
    await this.state.refresh();
  }

  ngOnDestroy() {
    this.state.setActive(false);
    this.state.onEvent = null;
    this.stopScan();
  }

  statusTone(s: string): Tone {
    return ({ running: 'info', starting: 'info', waiting_approval: 'warn', error: 'bad', idle: 'neutral' } as Record<string, Tone>)[s] || 'neutral';
  }

  onTopTab(i: number) {
    this.topTab.set(i);
    if (i === 1) { void this.state.loadRemotes(); if (!this.state.mobile) void this.state.loadDevices(); }
  }

  // ---- projects ----
  readonly proj = computed(() => this.projects.open());
  readonly projSessions = computed(() => this.projects.sessionsByProject().get(this.projects.openId() ?? '') ?? []);
  readonly projSchedules = computed(() => this.projects.schedulesByProject().get(this.projects.openId() ?? '') ?? []);

  projStats(id: string) {
    const sessions = this.projects.sessionsByProject().get(id) ?? [];
    return {
      sessions: sessions.length,
      active: sessions.filter((s) => s.status === 'running' || s.status === 'starting').length,
      waiting: sessions.filter((s) => s.status === 'waiting_approval').length,
      schedules: (this.projects.schedulesByProject().get(id) ?? []).length,
    };
  }

  openProject(id: string) {
    this.projects.openId.set(id);
    this.projTab.set(0);
    void (async () => {
      if (!this.state.models().length) await this.state.loadModels();
      this.sched.model ||= this.state.info()?.default_model || this.state.models()[0] || '';
      this.schedMounts[0].host ||= this.state.firstMount().host;
    })();
  }

  closeProject() { this.projects.openId.set(null); }

  newProject() {
    this.dialog.open(ProjectDialog, { width: '760px', maxWidth: '96vw', autoFocus: 'first-tabbable' }).afterClosed()
      .subscribe((p?: AgentProject | null) => { if (p) this.openProject(p.id); });
  }

  editProject(p: AgentProject, ev?: Event) {
    ev?.stopPropagation();
    this.dialog.open(ProjectDialog, { width: '760px', maxWidth: '96vw', data: { project: p }, autoFocus: 'first-tabbable' });
  }

  moveTo(kind: 'session' | 'schedule', id: string, projectId: string | null) {
    void this.notify.run(() => this.projects.assign(kind, id, projectId));
  }

  profileOf(p: AgentProject) { return p.multi_model ? this.state.profiles().find((x) => x.id === p.multi_model) ?? null : null; }
  modelLabel(p: AgentProject) {
    const pr = this.profileOf(p);
    if (pr) return 'Model per task · ' + pr.name;
    if (p.multi_model) return 'Model per task · ' + p.multi_model;
    return p.model || this.state.info()?.default_model || 'Default model';
  }
  /** Empty when the peer has no MCP servers. */
  mcpLabel(p: AgentProject) {
    const all = this.state.info()?.project_mcp ? this.state.info()?.mcp_servers ?? [] : [];
    if (!all.length) return '';
    return !p.mcp_servers ? 'All: ' + all.join(', ') : all.filter((n) => p.mcp_servers!.includes(n)).join(', ') || 'None';
  }
  approvalLabel(a: string) { return ({ ask_writes: 'Asks before writes', auto: 'Runs unattended', read_only: 'Read-only' } as Record<string, string>)[a] || a; }
  folderText(p: AgentProject) {
    return p.mounts.map((m) => this.state.folderLabel(m.host) + (m.mode === 'ro' ? ' (ro)' : '')).join('  ') || 'No folders';
  }
  projSummary(p: AgentProject) {
    const folders = p.mounts.map((m) => this.state.folderLabel(m.host).split('/').filter(Boolean).pop() + (m.mode === 'ro' ? ' (read-only)' : '')).join(', ');
    return [this.modelLabel(p), folders || 'no folders', p.network === 'none' ? 'no network' : ''].filter(Boolean).join(' · ');
  }

  exportProjects() {
    const a = document.createElement('a');
    a.href = URL.createObjectURL(new Blob([this.projects.exportJson()], { type: 'application/json' }));
    a.download = 'mtrxai-agent-projects.json';
    a.click();
    setTimeout(() => URL.revokeObjectURL(a.href), 1000);
  }

  importProjects() {
    const input = document.createElement('input');
    input.type = 'file';
    input.accept = 'application/json,.json';
    input.onchange = async () => {
      const f = input.files?.[0];
      if (!f) return;
      try { this.notify.ok((await this.projects.importJson(await f.text())) + ' project(s) imported'); } catch (e) { this.notify.error(e, 'Import failed'); }
    };
    input.click();
  }

  newSession() {
    this.dialog.open(NewSessionDialog, { width: '720px', maxWidth: '96vw', autoFocus: 'first-tabbable', data: { project: this.proj() } });
  }

  open(s: SessionMeta) {
    this.selectedTask.set(null);
    this.taskFilter.set(null);
    this.state.openSession(s);
  }

  async remove(s: SessionMeta, ev?: Event) {
    ev?.stopPropagation();
    if (!(await this.notify.confirm({ title: 'Delete this session?', message: this.state.onDevice() ? 'Files in its folders stay on the phone.' : this.state.info()?.project_sandbox ? 'Its sandbox is removed too, unless other sessions use it. Files in mounted folders stay.' : 'Its sandbox container is removed. Files in mounted folders stay.', confirm: 'Delete', danger: true }))) return;
    await this.notify.run(() => this.state.deleteSession(s.id), 'Session deleted');
  }

  async send() {
    const t = this.input().trim();
    if ((!t && !this.state.files().length) || this.state.uploading()) return;
    if (await this.notify.run(() => this.state.send(t))) this.input.set('');
  }

  readonly stopping = signal(false);
  async stop() {
    this.stopping.set(true);
    await this.notify.run(() => this.state.cancel());
    this.stopping.set(false);
  }

  attach(files: File[]) { void this.notify.run(async () => this.state.addFiles(files)); }

  onKey(ev: KeyboardEvent) {
    if (ev.key === 'Enter' && !ev.shiftKey && !this.state.mobile && !ev.isComposing) { ev.preventDefault(); void this.send(); }
  }

  voice() {
    void this.state.voice.toggle((text) => {
      if (this.state.autoSend() && this.state.current()) void this.notify.run(() => this.state.send(text, true));
      else this.input.update((v) => (v ? v + ' ' + text : text));
    });
  }

  approve(it: Item, ok: boolean, always = false) {
    void this.notify.run(() => this.state.approve(it, ok, always));
  }

  toggle(it: Item) {
    it.open = !it.open;
    this.state.items.update((l) => l.slice());
  }

  onPlanClick(ev: Event) {
    const g = (ev.target as Element).closest('[data-task]');
    if (!g) return;
    const id = g.getAttribute('data-task');
    this.selectedTask.set(this.selectedTask() === id ? null : id);
    if (!this.selectedTask()) this.taskFilter.set(null);
  }

  toggleTaskFilter() {
    const n = this.task();
    this.taskFilter.set(this.taskFilter() || !n ? null : subtreeIds(n));
  }

  taskDuration(n: PlanNode) {
    if (!n.started_at) return '';
    const s = Math.max(0, (n.finished_at || Math.floor(Date.now() / 1000)) - n.started_at);
    return s < 60 ? s + 's' : Math.floor(s / 60) + 'm ' + (s % 60) + 's';
  }

  private autoScroll() {
    const el = this.scroller()?.nativeElement;
    if (!el) return;
    if (el.scrollHeight - el.scrollTop - el.clientHeight < 160) requestAnimationFrame(() => (el.scrollTop = el.scrollHeight));
  }

  // ---- schedules ----
  toggleDay(d: number) {
    const i = this.sched.days.indexOf(d);
    if (i >= 0) this.sched.days.splice(i, 1); else this.sched.days.push(d);
  }

  async addSchedule() {
    const k = this.sched.kind;
    let schedule: Record<string, unknown>;
    if (k === 'once') {
      const at = Math.floor(new Date(this.sched.at).getTime() / 1000);
      if (!at) { this.notify.error('Pick a date and time.'); return; }
      schedule = { kind: 'once', at };
    } else if (k === 'interval') schedule = { kind: 'interval', every_minutes: Number(this.sched.every_minutes) || 60 };
    else if (k === 'weekly') schedule = { kind: 'weekly', days: this.sched.days.slice().sort(), time: this.sched.time };
    else schedule = { kind: 'daily', time: this.sched.time };
    const p = this.proj();
    const base = p
      ? { ...this.projects.sessionDefaults(p), model: p.model || this.state.info()?.default_model || this.state.models()[0] }
      : {
          model: this.sched.model, multi_model: this.sched.multi_model || undefined,
          mounts: this.schedMounts.filter((m) => m.host.trim()).map((m) => ({ host: m.host.trim(), container: m.container.trim() || undefined, mode: m.mode })),
        };
    const ok = await this.notify.run(async () => {
      const t = await this.state.createSchedule({
        ...base, name: this.sched.name || undefined, prompt: this.sched.prompt, schedule,
        approval_mode: this.sched.approval_mode, reuse_session: this.sched.reuse_session,
      });
      if (t && p) this.projects.linkSchedule(t.id, p.id);
    }, 'Schedule added');
    if (ok) { this.sched.name = ''; this.sched.prompt = ''; }
  }

  async deleteSchedule(t: Schedule) {
    if (!(await this.notify.confirm({ title: `Delete scheduled task "${t.name}"?`, confirm: 'Delete', danger: true }))) return;
    await this.notify.run(() => this.state.deleteSchedule(t));
  }

  /** Ports of a session as the user opens them. */
  ports(s: SessionMeta) {
    return (s.ports ?? []).map(parsePort).map((p) => {
      const at = `localhost:${p.outside || p.inside}`;
      const inside = s.execution !== 'host' && p.outside ? ` → ${p.inside}` : '';
      return p.protocol === 'tcp'
        ? { text: at + inside, url: this.state.isRemote() ? '' : 'http://' + at }
        : { text: `${at} (UDP)${inside}`, url: '' };
    });
  }

  editPorts(s: SessionMeta) { this.dialog.open(PortsDialog, { data: s, width: '560px', maxWidth: '95vw' }); }

  async toggleProtection() {
    const off = !this.state.current()?.unprotected;
    if (off && !(await this.notify.confirm({
      title: 'Switch the protection off for this session?',
      message: 'Its commands will be able to read and change all your files, and to approve their own requests. Other sessions stay protected.',
      confirm: 'Switch off', danger: true,
    }))) return;
    await this.notify.run(() => this.state.setProtection(!off), off ? 'This session runs without protection' : 'This session is protected again');
  }

  async switchModel(choice: { model: string } | { multi_model: string }) {
    const cur = this.state.current()!;
    if ('model' in choice ? !cur.multi_model && cur.model === choice.model : cur.multi_model?.id === choice.multi_model) return;
    // Work under way goes on: one model hands over at its next step, a plan is finished first.
    const later = cur.multi_model || 'multi_model' in choice ? 'It starts with your next message' : 'The agent switches at its next step';
    await this.notify.run(() => this.state.setModel(choice), this.state.busy() ? later : undefined);
  }

  async runSchedule(t: Schedule) {
    await this.notify.run(() => this.state.runSchedule(t));
  }

  // ---- pairing ----
  async createPairing() {
    this.pairMsg.set('');
    try {
      const code = await this.state.createPairing(this.pairName);
      this.pairCode.set(code);
      try {
        const qr = qrcode(0, 'L');
        qr.addData(code);
        qr.make();
        this.pairQr.set(qr.createDataURL(4, 8));
      } catch { this.pairQr.set(''); }
    } catch (e) { this.pairMsg.set(errMsg(e)); }
  }

  readonly pinFor = signal<string | null>(null);
  newPin = '';

  relayLabel(): string {
    const relay = this.state.relay();
    if (relay === 'ready') return 'Paired devices reach this computer from any network.';
    if (relay === 'connecting') return 'Connecting to the relay. Until then paired devices reach this computer only from the same network.';
    return 'No relay in use: paired devices reach this computer only from the same network.';
  }

  approvalsLabel(a?: string): string {
    if (a === 'on') return 'May approve changes to this peer, with its PIN.';
    if (a === 'locked') return 'Too many wrong PINs: approving changes to this peer is blocked.';
    return 'Changes to this peer that agents ask for can only be approved here.';
  }

  editPin(id: string | null) { this.newPin = ''; this.pinFor.set(id); }

  async savePin(id: string) {
    if (await this.notify.run(() => this.state.setApprovalPin(id, this.newPin), 'Approval PIN saved. Enter it on the device when it approves a change.')) this.editPin(null);
  }

  async removePin(id: string) {
    await this.notify.run(() => this.state.setApprovalPin(id, null), 'Changes to this peer can now only be approved here');
  }

  async revoke(id: string) {
    if (!(await this.notify.confirm({ title: 'Revoke this device?', message: 'It will no longer be able to control this peer.', confirm: 'Revoke', danger: true }))) return;
    await this.notify.run(() => this.state.revokeDevice(id));
  }

  async pair(code?: string) {
    const c = (code || this.pasteCode).trim();
    if (!c) return;
    this.pairMsg.set('Pairing…');
    try {
      this.pairMsg.set(await this.state.addRemote(c));
      this.pasteCode = '';
      this.topTab.set(0);
    } catch (e) { this.pairMsg.set(errMsg(e)); }
  }

  async forget(id: string) {
    if (!(await this.notify.confirm({ title: 'Forget this paired peer?', confirm: 'Forget', danger: true }))) return;
    await this.notify.run(() => this.state.removeRemote(id));
  }

  mountText(s: SessionMeta) {
    return (s.mounts || []).map((m) => (m.container || m.host) + ':' + m.mode).join('  ');
  }

  notify_copy(t: string) { void this.notify.copy(t, 'Pairing code copied'); }

  canScan() { return 'BarcodeDetector' in window && !!navigator.mediaDevices?.getUserMedia; }

  async startScan() {
    try {
      const detector = new (window as any).BarcodeDetector({ formats: ['qr_code'] });
      const stream = await navigator.mediaDevices.getUserMedia({ video: { facingMode: 'environment' } });
      this.scanning.set(true);
      this.scanStream = stream;
      await new Promise((r) => setTimeout(r));
      const video = this.scanVideo()!.nativeElement;
      video.srcObject = stream;
      await video.play();
      this.scanTimer = setInterval(async () => {
        try {
          const codes = await detector.detect(video);
          const hit = codes.find((c: any) => (c.rawValue || '').startsWith('mtrxai-pair:'));
          if (hit) { this.stopScan(); await this.pair(hit.rawValue); }
        } catch { /* keep scanning */ }
      }, 400);
    } catch (e) {
      this.stopScan();
      this.pairMsg.set('Camera unavailable: ' + errMsg(e));
    }
  }

  stopScan() {
    if (this.scanTimer) clearInterval(this.scanTimer);
    this.scanStream?.getTracks().forEach((t) => t.stop());
    this.scanStream = null;
    this.scanning.set(false);
  }
}
