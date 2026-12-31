import { Component, computed, inject, signal } from '@angular/core';
import { FormsModule } from '@angular/forms';
import { MAT_DIALOG_DATA, MatDialogModule, MatDialogRef } from '@angular/material/dialog';
import { MatFormFieldModule } from '@angular/material/form-field';
import { MatInputModule } from '@angular/material/input';
import { MatSelectModule } from '@angular/material/select';
import { MatButtonModule } from '@angular/material/button';
import { MatIconModule } from '@angular/material/icon';
import { MatButtonToggleModule } from '@angular/material/button-toggle';
import { MatCheckboxModule } from '@angular/material/checkbox';
import { AgentsState, blankMount } from './agents.state';
import { AgentProject, ProjectsStore } from './projects';
import { MountsEditor } from './mounts-editor';
import { PortsEditor } from './ports-editor';
import { Notify } from '../../core/notify';

/** Create or edit a project: the settings every session and schedule in it starts from. */
@Component({
  selector: 'app-project-dialog',
  imports: [FormsModule, MatDialogModule, MatFormFieldModule, MatInputModule, MatSelectModule, MatButtonModule, MatIconModule, MatButtonToggleModule, MatCheckboxModule, MountsEditor, PortsEditor],
  template: `
    <h2 mat-dialog-title>{{ editing ? 'Project settings' : 'New project' }} · {{ state.targetName() }}</h2>
    <mat-dialog-content class="stack">
      <div class="two">
        <mat-form-field><mat-label>Name</mat-label><input matInput [(ngModel)]="p.name" required placeholder="e.g. mtrxAI peer" /></mat-form-field>
        <mat-form-field><mat-label>Description</mat-label><input matInput [(ngModel)]="p.description" placeholder="Optional" /></mat-form-field>
      </div>

      <section>
        <h3>Folders and access</h3>
        @if (locked) {
          <div class="infobox">All sessions of this project share one sandbox. Its folders, network, image and ports can be changed on {{ state.targetName() }}.</div>
        } @else { <app-mounts-editor [mounts]="p.mounts" placeholder="Named after the project" /> }
      </section>

      <section>
        <h3>Permissions</h3>
        <div class="two">
          <mat-form-field><mat-label>Approvals</mat-label>
            <mat-select [(ngModel)]="p.approval_mode">
              <mat-option value="ask_writes">Ask before writes and commands</mat-option>
              <mat-option value="auto">Run everything without asking</mat-option>
              <mat-option value="read_only">Read-only</mat-option>
            </mat-select></mat-form-field>
          @if (!state.onDevice()) {
            <mat-form-field><mat-label>Network</mat-label>
              <mat-select [(ngModel)]="p.network" [disabled]="p.execution === 'host' || locked">
                <mat-option value="bridge">Internet access</mat-option>
                <mat-option value="none">No network</mat-option>
              </mat-select></mat-form-field>
          }
        </div>
        @if (state.onDevice()) { <div class="warnbox">Commands run on this phone with the app's own permissions and no sandbox. File tools stay inside the folders above, but a shell command could reach the app's other data, so keep approvals on unless you trust the task.</div> }
      </section>

      @if (!state.onDevice()) {
      <section>
        <h3>Sandbox</h3>
        <div class="two">
          @if (state.info()?.execution) {
            <mat-form-field><mat-label>Run in</mat-label>
              <mat-select [(ngModel)]="runIn">
                <mat-option value="container">Isolated container</mat-option>
                <mat-option value="host" [disabled]="!state.info()?.execution?.host_available">The computer, {{ state.hostProtected() ? 'protected' : 'unprotected' }}</mat-option>
                @if (state.mayUnprotect()) { <mat-option value="unprotected">The computer, unprotected</mat-option> }
              </mat-select></mat-form-field>
          }
          <mat-form-field><mat-label>Image</mat-label>
            <input matInput class="mono" [(ngModel)]="p.image" [disabled]="p.execution === 'host' || locked" [placeholder]="'default: ' + (state.info()?.default_image || '')" /></mat-form-field>
        </div>
        @if (p.execution === 'host' && state.hostProtected() && !p.unprotected) {
          <div class="infobox">Agents can only use the folders of this project and the installed programs. Your other files stay out of their reach. Git works too: you approve each private repository once.</div>
        } @else if (p.execution === 'host') {
          <div class="warnbox">Sessions run as your user with no isolation: read-only folders are not enforced. Keep approvals on unless you trust the work.</div>
        }
        @if (p.execution !== 'host' && state.info()?.project_sandbox && !locked) {
          <div class="infobox">All sessions of this project share one container: the same files, installed programs and running servers.{{ shared ? ' Changes to it apply to all of them.' : '' }}</div>
        }
        @if (state.info()?.ports && !locked) { <app-ports-editor [ports]="p.ports!" [host]="p.execution === 'host'" [unprotected]="!!p.unprotected" /> }
      </section>
      }

      @if (mcp.length) {
      <section>
        <h3>MCP servers</h3>
        <mat-button-toggle-group hideSingleSelectionIndicator [value]="p.mcp_servers ? 'some' : 'all'" (change)="chooseMcp($event.value)" aria-label="MCP servers of this project">
          <mat-button-toggle value="all">All</mat-button-toggle>
          <mat-button-toggle value="some">Only these</mat-button-toggle>
        </mat-button-toggle-group>
        @if (p.mcp_servers) {
          <div class="checks">
            @for (n of mcp; track n) { <mat-checkbox [checked]="p.mcp_servers.includes(n)" (change)="toggleMcp(n, $event.checked)">{{ n }}</mat-checkbox> }
          </div>
        }
        <div class="small muted">{{ p.mcp_servers ? 'Applies to new sessions.' : 'Every server enabled on ' + state.targetName() + ', also those you add later. Applies to new sessions.' }}</div>
      </section>
      }

      <section>
        <h3>Models</h3>
        @if (state.profiles().length) {
          <mat-button-toggle-group hideSingleSelectionIndicator [value]="p.multi_model ? 'multi' : 'single'" (change)="setMode($event.value)" aria-label="Model mode">
            <mat-button-toggle value="single">One model</mat-button-toggle>
            <mat-button-toggle value="multi">A model per task</mat-button-toggle>
          </mat-button-toggle-group>
        }
        @if (p.multi_model) {
          <mat-form-field><mat-label>Routing profile</mat-label>
            <mat-select [(ngModel)]="p.multi_model">
              @for (pr of state.profiles(); track pr.id) { <mat-option [value]="pr.id">{{ pr.name }}</mat-option> }
            </mat-select>
            <mat-hint>A planner splits each request into subtasks and sends each one to the model set for its type.</mat-hint></mat-form-field>
          @if (profile(); as pr) {
            <div class="routes">
              <div class="rh">Task</div><div class="rh">Effort</div><div class="rh">Model</div>
              @for (r of pr.routes; track $index) {
                <div>{{ r.task }}@if (r.description) { <span class="small muted"> · {{ r.description }}</span> }</div>
                <div class="small">{{ r.effort || 'any' }}</div>
                <div class="mono small">{{ r.model }}</div>
              }
            </div>
            <div class="small muted">Routes are edited in Settings › Agents and are shared by every project that uses this profile.</div>
          }
        }
        <mat-form-field><mat-label>{{ p.multi_model ? 'Fallback model' : 'Model' }}</mat-label>
          @if (state.models().length) {
            <mat-select [(ngModel)]="p.model">
              <mat-option value="">Peer default{{ state.info()?.default_model ? ' (' + state.info()!.default_model + ')' : '' }}</mat-option>
              @for (m of state.models(); track m) { <mat-option [value]="m">{{ m }}</mat-option> }
            </mat-select>
          } @else { <input matInput [(ngModel)]="p.model" placeholder="model name" /> }
        </mat-form-field>
        @if (!state.profiles().length) {
          <div class="small muted">To give each kind of task its own model, add multi-model routing profiles on {{ state.targetName() }}.</div>
        }
      </section>
    </mat-dialog-content>
    <mat-dialog-actions>
      @if (editing) { <button mat-button class="danger" (click)="remove()"><mat-icon svgIcon="delete" /> Delete project</button> }
      <span class="spacer"></span>
      <button mat-button mat-dialog-close>Cancel</button>
      <button mat-flat-button (click)="save()" [disabled]="!p.name.trim() || saving()">{{ saving() ? 'Saving…' : editing ? 'Save' : 'Create project' }}</button>
    </mat-dialog-actions>
  `,
  styles: `
    section { display: flex; flex-direction: column; gap: 6px; }
    h3 { margin: 12px 0 2px; font: var(--mat-sys-title-small); color: var(--mat-sys-on-surface); }
    mat-button-toggle-group { align-self: flex-start; }
    .two { display: grid; grid-template-columns: repeat(auto-fit, minmax(220px, 1fr)); gap: 8px; }
    .routes { display: grid; grid-template-columns: 1fr auto 1fr; gap: 6px 16px; padding: 10px 12px; border: 1px solid var(--app-border); border-radius: 8px; font: var(--mat-sys-body-small); }
    .rh { color: var(--app-muted); font: var(--mat-sys-label-small); text-transform: uppercase; letter-spacing: .06em; }
    .infobox { padding: 10px 12px; border-radius: 8px; color: var(--mat-sys-on-surface-variant); background: var(--mat-sys-surface-container-high); font: var(--mat-sys-body-small); }
    .warnbox { padding: 10px 12px; border-radius: 8px; color: var(--app-warn); background: rgba(251,191,36,.08); border: 1px solid rgba(251,191,36,.25); font: var(--mat-sys-body-small); }
    .checks { display: flex; flex-wrap: wrap; gap: 0 16px; }
    .danger { color: var(--app-bad); }
    .spacer { flex: 1; }
  `,
})
export class ProjectDialog {
  readonly state = inject(AgentsState);
  private store = inject(ProjectsStore);
  private notify = inject(Notify);
  private ref = inject(MatDialogRef<ProjectDialog>);
  private data = inject<{ project?: AgentProject } | null>(MAT_DIALOG_DATA, { optional: true });
  readonly editing = !!this.data?.project;
  readonly p: AgentProject = this.data?.project
    ? structuredClone(this.data.project)
    : {
        id: this.store.newId(), name: '', description: '', created_at: Math.floor(Date.now() / 1000),
        mounts: [this.state.onDevice() ? blankMount(0) : this.state.firstMount()],
        image: '', network: (this.state.info()?.default_network as 'bridge' | 'none') || 'bridge',
        ports: [],
        execution: this.state.onDevice() ? 'host' : this.state.info()?.execution ? (this.state.info()?.execution?.default === 'host' ? 'host' : 'container') : undefined,
        approval_mode: this.state.info()?.default_approval || 'ask_writes',
        model: this.state.info()?.default_model || '', multi_model: '',
      };
  /** The project has a container already. */
  readonly shared = this.editing && !!this.store.sandboxOf(this.p);
  /** Only the computer itself changes what its containers can reach. */
  readonly locked = this.shared && this.state.isRemote();
  private readonly before = this.shared ? JSON.stringify(this.store.sandboxSettings(this.p)) : '';
  private readonly imageBefore = this.p.image || '';
  readonly saving = signal(false);
  readonly mcp = this.state.info()?.project_mcp ? this.state.info()?.mcp_servers ?? [] : [];
  private mode = signal(this.p.multi_model ? 'multi' : 'single');
  readonly profile = computed(() => { this.mode(); return this.state.profiles().find((x) => x.id === this.p.multi_model) ?? null; });

  constructor() {
    this.p.ports ??= [];
    if (!this.state.models().length) void this.state.loadModels();
  }

  setMode(m: string) {
    this.p.multi_model = m === 'multi' ? this.state.profiles()[0]?.id ?? '' : '';
    this.mode.set(m);
  }

  chooseMcp(which: string) { this.p.mcp_servers = which === 'some' ? [...this.mcp] : undefined; }
  toggleMcp(name: string, on: boolean) {
    const rest = this.p.mcp_servers!.filter((n) => n !== name);
    this.p.mcp_servers = on ? [...rest, name] : rest;
  }

  get runIn() { return this.p.execution === 'host' && this.p.unprotected && this.state.mayUnprotect() ? 'unprotected' : this.p.execution; }
  set runIn(v: string | undefined) {
    this.p.unprotected = v === 'unprotected' || undefined;
    this.p.execution = v === 'container' ? 'container' : 'host';
  }

  async save() {
    this.p.name = this.p.name.trim();
    this.p.mounts = this.p.mounts.filter((m) => m.host.trim());
    this.p.ports = this.p.ports!.filter((r) => r.inside);
    if (this.state.onDevice()) {
      this.p.execution = 'host';
      if (!this.p.mounts.length) {
        const slug = this.p.name.toLowerCase().replace(/[^\p{L}\p{N}]+/gu, '-').replace(/^-+|-+$/g, '');
        this.p.mounts = [{ ...blankMount(0), host: this.state.deviceFolder(slug || this.p.id) }];
      }
    }
    const sandbox = this.store.sandboxSettings(this.p);
    if (this.shared && !this.locked && this.p.execution !== 'host' && JSON.stringify(sandbox) !== this.before) {
      const newImage = (this.p.image || '') !== this.imageBefore;
      const ok = await this.notify.confirm({
        title: newImage ? 'Replace the sandbox of this project?' : 'Restart the sandbox of this project?',
        message: newImage
          ? 'Its sessions share it. Programs running in it stop, and files outside your folders are lost, including what agents installed.'
          : 'Its sessions share it. Programs running in it stop, its files are kept.',
        confirm: newImage ? 'Replace' : 'Restart', danger: newImage,
      });
      if (!ok) return;
      this.saving.set(true);
      const done = await this.notify.run(() => this.state.setProjectSandbox(this.p.id, sandbox));
      this.saving.set(false);
      if (!done) return;
    }
    this.saving.set(true);
    const saved = await this.notify.run(() => this.store.save(this.p));
    this.saving.set(false);
    if (!saved) return;
    this.ref.close(this.p);
  }

  async remove() {
    const ok = await this.notify.confirm({
      title: `Delete project "${this.p.name}"?`,
      message: 'Its sessions and schedules are not deleted: they move to "Other sessions" unless another project uses their folders.',
      confirm: 'Delete', danger: true,
    });
    if (!ok) return;
    if (!(await this.notify.run(() => this.store.remove(this.p.id)))) return;
    this.ref.close(null);
  }
}
