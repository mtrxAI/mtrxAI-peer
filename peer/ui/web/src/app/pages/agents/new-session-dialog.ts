import { Component, computed, inject, signal } from '@angular/core';
import { NgTemplateOutlet } from '@angular/common';
import { FormsModule } from '@angular/forms';
import { MAT_DIALOG_DATA, MatDialogModule, MatDialogRef } from '@angular/material/dialog';
import { MatFormFieldModule } from '@angular/material/form-field';
import { MatInputModule } from '@angular/material/input';
import { MatSelectModule } from '@angular/material/select';
import { MatButtonModule } from '@angular/material/button';
import { MatIconModule } from '@angular/material/icon';
import { MatExpansionModule } from '@angular/material/expansion';
import { MatTooltipModule } from '@angular/material/tooltip';
import { AgentsState, Mount, blankMount } from './agents.state';
import { MountsEditor } from './mounts-editor';
import { PortRow, PortsEditor, portList } from './ports-editor';
import { AgentProject, ProjectsStore } from './projects';
import { AttachButton, FileChips, FileDrop } from '../../shared/attachments';
import { Notify } from '../../core/notify';
import { errMsg } from '../../core/api';

@Component({
  selector: 'app-new-session-dialog',
  imports: [NgTemplateOutlet, FormsModule, MatDialogModule, MatFormFieldModule, MatInputModule, MatSelectModule, MatButtonModule, MatIconModule, MatExpansionModule, MatTooltipModule, MountsEditor, PortsEditor, AttachButton, FileChips, FileDrop],
  template: `
    <h2 mat-dialog-title>New agent session · {{ project?.name || state.targetName() }}</h2>
    <mat-dialog-content class="stack" (appFileDrop)="attach($event)" [dropDisabled]="!canAttach">
      <mat-form-field><mat-label>What should the agent do?</mat-label>
        <textarea matInput rows="3" [(ngModel)]="prompt" placeholder="e.g. Fix the failing tests in the api package"></textarea>
        @if (canAttach) { <app-attach-button matSuffix (files)="attach($event)" /> }
        <button mat-icon-button matSuffix (click)="dictate()" [disabled]="state.voice.transcribing()" [matTooltip]="state.voice.recording() ? 'Stop recording' : 'Dictate'">
          <mat-icon [svgIcon]="state.voice.recording() ? 'stop_circle' : 'mic'" /></button>
        <mat-hint>{{ state.voice.recording() ? 'Recording… ' + state.voice.seconds() + 's' : state.voice.transcribing() ? 'Transcribing…' : 'Optional: you can also start empty and type in the session.' }}</mat-hint>
      </mat-form-field>
      @if (files().length) { <app-file-chips [files]="chips()" removable (remove)="detach($event)" /> }
      @if (state.voice.error()) { <p class="error-text small">{{ state.voice.error() }}</p> }

      @if (project) {
        <div class="proj">
          <mat-icon svgIcon="folder_special" />
          <div class="min0">
            <div>Uses the settings of <b>{{ project.name }}</b></div>
            <div class="small muted ellipsis">{{ summary() }}</div>
          </div>
        </div>
        <mat-expansion-panel class="adv">
          <mat-expansion-panel-header><mat-panel-title>Change for this session only</mat-panel-title></mat-expansion-panel-header>
          <div class="stack"><ng-container [ngTemplateOutlet]="settings" /></div>
        </mat-expansion-panel>
      } @else {
        <ng-container [ngTemplateOutlet]="settings" />
      }
      <ng-template #settings>
      @if (state.profiles().length) {
        <mat-form-field><mat-label>Mode</mat-label>
          <mat-select [(ngModel)]="multi">
            <mat-option value="">Single model</mat-option>
            @for (p of state.profiles(); track p.id) { <mat-option [value]="p.id">Multi-model: {{ p.name }}</mat-option> }
          </mat-select>
          @if (multi) { <mat-hint>A planner splits each request into subtasks and routes each to the model set for its type and effort.</mat-hint> }
        </mat-form-field>
      }
      <mat-form-field><mat-label>{{ multi ? 'Fallback model' : 'Model' }}</mat-label>
        @if (state.models().length) {
          <mat-select [(ngModel)]="model">@for (m of state.models(); track m) { <mat-option [value]="m">{{ m }}</mat-option> }</mat-select>
        } @else { <input matInput [(ngModel)]="model" placeholder="model name" /> }
      </mat-form-field>

      @if (inShared) {
        <div class="infobox">Folders, image, network and ports are those of the project: all its sessions share one sandbox.</div>
      } @else { <app-mounts-editor [mounts]="mounts" /> }

      <div class="two">
        @if (hasExecution() && !state.onDevice() && !inShared) {
          <mat-form-field><mat-label>Run in</mat-label>
            <mat-select [(ngModel)]="runIn">
              <mat-option value="container">Isolated container{{ engineLabel() ? ' (' + engineLabel() + ')' : '' }}</mat-option>
              <mat-option value="host" [disabled]="!state.info()?.execution?.host_available">This computer, {{ state.hostProtected() ? 'protected' : 'unprotected' }}</mat-option>
              @if (state.mayUnprotect()) { <mat-option value="unprotected">This computer, unprotected</mat-option> }
            </mat-select>
          </mat-form-field>
        }
        <mat-form-field><mat-label>Approvals</mat-label>
          <mat-select [(ngModel)]="approval">
            <mat-option value="ask_writes">Ask before writes and commands</mat-option>
            <mat-option value="auto">Run everything</mat-option>
            <mat-option value="read_only">Read-only</mat-option>
          </mat-select>
        </mat-form-field>
        @if (!state.onDevice() && !inShared) {
          <mat-form-field><mat-label>Network</mat-label>
            <mat-select [(ngModel)]="network" [disabled]="execution === 'host'">
              <mat-option value="bridge">Internet access</mat-option>
              <mat-option value="none">No network</mat-option>
            </mat-select>
          </mat-form-field>
        }
      </div>
      @if (state.onDevice()) {
        <div class="warnbox">Commands run on this phone with the app's own permissions and no sandbox. File tools stay inside the folders above, but a shell command could reach the app's other data, so keep approvals on unless you trust the task.</div>
      } @else if (execution === 'host' && state.hostProtected() && !unprotected) {
        <div class="infobox">The agent can only use the folders above and the installed programs. Your other files, passwords and the approvals of this app stay out of its reach. Git works too: you approve each private repository once.{{ state.info()?.execution?.host_protection?.network ? '' : ' It has no network access: this system is too old to limit it safely.' }}</div>
      } @else if (execution === 'host') {
        <div class="warnbox">The agent runs as your user with no isolation: commands can read and change anything you can, and read-only folders are not enforced. Keep approvals on unless you trust the task.</div>
      }
      @if (state.info()?.ports && !project) { <app-ports-editor [ports]="ports" [host]="execution === 'host'" [unprotected]="unprotected" /> }
      </ng-template>
      <mat-expansion-panel class="adv">
        <mat-expansion-panel-header><mat-panel-title>Advanced</mat-panel-title></mat-expansion-panel-header>
        <mat-form-field class="full"><mat-label>Title</mat-label><input matInput [(ngModel)]="title" /></mat-form-field>
        @if (!state.onDevice() && !inShared) {
          <mat-form-field class="full"><mat-label>Sandbox image</mat-label><input matInput class="mono" [(ngModel)]="image" [placeholder]="'default: ' + (state.info()?.default_image || '')" /></mat-form-field>
        }
      </mat-expansion-panel>
      @if (error()) { <p class="error-text">{{ error() }}</p> }
    </mat-dialog-content>
    <mat-dialog-actions align="end">
      <button mat-button mat-dialog-close>Cancel</button>
      <button mat-flat-button (click)="start()" [disabled]="busy() || !model">{{ busy() ? 'Starting…' : 'Start session' }}</button>
    </mat-dialog-actions>
  `,
  styles: `
    .two { display: grid; grid-template-columns: repeat(auto-fit, minmax(180px, 1fr)); gap: 8px; }
    .infobox { padding: 10px 12px; border-radius: 8px; color: var(--mat-sys-on-surface-variant); background: var(--mat-sys-surface-container-high); font: var(--mat-sys-body-small); }
    .warnbox { padding: 10px 12px; border-radius: 8px; color: var(--app-warn); background: rgba(251,191,36,.08); border: 1px solid rgba(251,191,36,.25); font: var(--mat-sys-body-small); }
    .proj { display: flex; gap: 12px; align-items: center; padding: 10px 12px; border-radius: 8px; border: 1px solid var(--app-border); background: var(--app-card); }
    .proj mat-icon { color: var(--mat-sys-primary); flex: none; }
    .min0 { min-width: 0; }
    .adv { background: transparent; box-shadow: none !important; border: 1px solid var(--app-border); }
  `,
})
export class NewSessionDialog {
  readonly state = inject(AgentsState);
  private ref = inject(MatDialogRef<NewSessionDialog>);
  private projects = inject(ProjectsStore);
  readonly project: AgentProject | null = inject<{ project?: AgentProject } | null>(MAT_DIALOG_DATA, { optional: true })?.project ?? null;
  private notify = inject(Notify);
  readonly info = this.state.info();
  /** The session joins the container of its project, so it has no such settings of its own. */
  readonly inShared = !!this.project && !!this.info?.project_sandbox && this.project.execution !== 'host';
  readonly canAttach = !!this.info?.max_upload_bytes;
  readonly files = signal<File[]>([]);
  readonly chips = computed(() => this.files().map((f) => ({ name: f.name, size: f.size })));
  prompt = '';
  title = '';
  image = '';
  multi = '';
  model = this.info?.default_model || '';
  approval = this.info?.default_approval || 'ask_writes';
  network = this.info?.default_network || 'bridge';
  execution = this.info?.execution?.default === 'host' && this.info?.execution?.host_available ? 'host' : 'container';
  unprotected = false;
  mounts: Mount[] = [this.state.firstMount()];
  ports: PortRow[] = [];
  readonly busy = signal(false);
  readonly error = signal('');

  constructor() {
    const p = this.project;
    if (p) {
      this.model = p.model || this.model;
      this.multi = p.multi_model || '';
      this.approval = p.approval_mode || this.approval;
      this.network = p.network || this.network;
      if (p.execution && this.hasExecution()) this.execution = p.execution;
      this.unprotected = this.execution === 'host' && !!p.unprotected && this.state.mayUnprotect();
      this.image = p.image || '';
      if (this.state.onDevice()) this.execution = 'host';
      this.ports = structuredClone(p.ports ?? []);
      this.mounts = p.mounts.length ? structuredClone(p.mounts) : [blankMount(0)];
    }
    void this.state.loadModels().then(() => { if (!this.model) this.model = this.state.models()[0] ?? ''; });
  }

  summary() {
    const p = this.project!;
    const prof = this.state.profiles().find((x) => x.id === p.multi_model);
    const folders = p.mounts.map((m) => this.state.folderLabel(m.host).split('/').filter(Boolean).pop() + (m.mode === 'ro' ? ' (read-only)' : '')).join(', ');
    const approvals: Record<string, string> = { ask_writes: 'asks before writes', auto: 'runs unattended', read_only: 'read-only' };
    return [prof ? 'model per task: ' + prof.name : (p.model || 'default model'), folders || 'no folders', approvals[p.approval_mode] || p.approval_mode,
      p.network === 'none' && !this.state.onDevice() ? 'no network' : '', this.unprotected ? 'without protection' : '',
      this.state.info()?.ports && p.ports?.length ? 'ports ' + p.ports.map((r) => r.outside || r.inside).join(', ') : ''].filter(Boolean).join(' · ');
  }

  get runIn() { return this.execution === 'host' && this.unprotected ? 'unprotected' : this.execution; }
  set runIn(v: string) {
    this.unprotected = v === 'unprotected';
    this.execution = v === 'container' ? 'container' : 'host';
  }

  hasExecution() { return !!this.state.info()?.execution; }
  engineLabel() {
    const d = this.state.info()?.docker;
    const names: Record<string, string> = { docker: 'Docker', podman: 'Podman', nerdctl: 'nerdctl' };
    return d?.available ? (names[d.engine || ''] || (d.engine ? 'Container engine' : '')) + (d.version ? ' ' + d.version : '') : '';
  }

  dictate() {
    void this.state.voice.toggle((t) => (this.prompt = this.prompt ? this.prompt + ' ' + t : t));
  }

  attach(files: File[]) { this.files.update((l) => [...l, ...files]); }
  detach(i: number) { this.files.update((l) => l.filter((_, n) => n !== i)); }

  async start() {
    this.busy.set(true);
    this.error.set('');
    const files = this.files();
    try {
      const meta = await this.state.createSession({
        title: this.title || (files.length ? this.prompt.trim().slice(0, 60) || files[0].name : undefined), model: this.model, multi_model: this.multi || undefined, approval_mode: this.approval,
        network: this.execution === 'host' ? undefined : this.network, execution: this.hasExecution() ? this.execution : undefined,
        unprotected: this.unprotected || undefined,
        ports: this.state.info()?.ports ? portList(this.ports, this.execution === 'host') : undefined,
        project: this.project?.id, image: this.image || undefined, prompt: files.length ? undefined : this.prompt || undefined,
        mounts: this.mounts.filter((m) => m.host.trim()).map((m) => ({ host: m.host.trim(), container: m.container.trim() || undefined, mode: m.mode })),
      });
      if (this.project) this.projects.linkSession(meta.id, this.project.id);
      this.ref.close(true);
      if (files.length) {
        // The files need the session first. If they fail, the message waits in its composer.
        this.state.input.set(this.prompt);
        await this.notify.run(async () => {
          this.state.addFiles(files);
          await this.state.send(this.prompt);
          this.state.input.set('');
        });
      }
    } catch (e) {
      this.error.set(errMsg(e));
    } finally {
      this.busy.set(false);
    }
  }
}
