import { Component, inject, signal } from '@angular/core';
import { FormsModule } from '@angular/forms';
import { MatDialogModule, MatDialogRef } from '@angular/material/dialog';
import { MatFormFieldModule } from '@angular/material/form-field';
import { MatInputModule } from '@angular/material/input';
import { MatSelectModule } from '@angular/material/select';
import { MatButtonModule } from '@angular/material/button';
import { MatIconModule } from '@angular/material/icon';
import { MatExpansionModule } from '@angular/material/expansion';
import { MatTooltipModule } from '@angular/material/tooltip';
import { AgentsState, Mount, blankMount } from './agents.state';
import { MountsEditor } from './mounts-editor';
import { errMsg } from '../../core/api';

@Component({
  selector: 'app-new-session-dialog',
  imports: [FormsModule, MatDialogModule, MatFormFieldModule, MatInputModule, MatSelectModule, MatButtonModule, MatIconModule, MatExpansionModule, MatTooltipModule, MountsEditor],
  template: `
    <h2 mat-dialog-title>New agent session · {{ state.targetName() }}</h2>
    <mat-dialog-content class="stack">
      <mat-form-field><mat-label>What should the agent do?</mat-label>
        <textarea matInput rows="3" [(ngModel)]="prompt" placeholder="e.g. Fix the failing tests in the api package"></textarea>
        <button mat-icon-button matSuffix (click)="dictate()" [disabled]="state.transcribing()" [matTooltip]="state.recording() ? 'Stop recording' : 'Dictate'">
          <mat-icon [svgIcon]="state.recording() ? 'stop_circle' : 'mic'" /></button>
        <mat-hint>{{ state.recording() ? 'Recording… ' + state.recSeconds() + 's' : state.transcribing() ? 'Transcribing…' : 'Optional: you can also start empty and type in the session.' }}</mat-hint>
      </mat-form-field>
      @if (state.voiceError()) { <p class="error-text small">{{ state.voiceError() }}</p> }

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

      <app-mounts-editor [mounts]="mounts" />

      <div class="two">
        @if (hasExecution()) {
          <mat-form-field><mat-label>Run in</mat-label>
            <mat-select [(ngModel)]="execution">
              <mat-option value="container">Isolated container{{ engineLabel() ? ' (' + engineLabel() + ')' : '' }}</mat-option>
              <mat-option value="host" [disabled]="!state.info()?.execution?.host_available">Directly on this computer (no sandbox)</mat-option>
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
        <mat-form-field><mat-label>Network</mat-label>
          <mat-select [(ngModel)]="network" [disabled]="execution === 'host'">
            <mat-option value="bridge">Internet access</mat-option>
            <mat-option value="none">No network</mat-option>
          </mat-select>
        </mat-form-field>
      </div>
      @if (execution === 'host') {
        <div class="warnbox">The agent runs as your user with no isolation: commands can read and change anything you can, and read-only folders are not enforced. Keep approvals on unless you trust the task.</div>
      }
      <mat-expansion-panel class="adv">
        <mat-expansion-panel-header><mat-panel-title>Advanced</mat-panel-title></mat-expansion-panel-header>
        <mat-form-field class="full"><mat-label>Title</mat-label><input matInput [(ngModel)]="title" /></mat-form-field>
        <mat-form-field class="full"><mat-label>Sandbox image</mat-label><input matInput class="mono" [(ngModel)]="image" [placeholder]="'default: ' + (state.info()?.default_image || '')" /></mat-form-field>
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
    .warnbox { padding: 10px 12px; border-radius: 8px; color: var(--app-warn); background: rgba(251,191,36,.08); border: 1px solid rgba(251,191,36,.25); font: var(--mat-sys-body-small); }
    .adv { background: transparent; box-shadow: none !important; border: 1px solid var(--app-border); }
  `,
})
export class NewSessionDialog {
  readonly state = inject(AgentsState);
  private ref = inject(MatDialogRef<NewSessionDialog>);
  readonly info = this.state.info();
  prompt = '';
  title = '';
  image = '';
  multi = '';
  model = this.info?.default_model || '';
  approval = this.info?.default_approval || 'ask_writes';
  network = this.info?.default_network || 'bridge';
  execution = this.info?.execution?.default === 'host' && this.info?.execution?.host_available ? 'host' : 'container';
  mounts: Mount[] = [{ ...blankMount(0), host: this.info?.allowed_mount_roots?.[0] ?? '' }];
  readonly busy = signal(false);
  readonly error = signal('');

  constructor() {
    void this.state.loadModels().then(() => { if (!this.model) this.model = this.state.models()[0] ?? ''; });
  }

  hasExecution() { return !!this.state.info()?.execution; }
  engineLabel() {
    const d = this.state.info()?.docker;
    const names: Record<string, string> = { docker: 'Docker', podman: 'Podman', nerdctl: 'nerdctl' };
    return d?.available ? (names[d.engine || ''] || (d.engine ? 'Container engine' : '')) + (d.version ? ' ' + d.version : '') : '';
  }

  dictate() {
    void this.state.toggleRecord((t) => (this.prompt = this.prompt ? this.prompt + ' ' + t : t));
  }

  async start() {
    this.busy.set(true);
    this.error.set('');
    try {
      await this.state.createSession({
        title: this.title || undefined, model: this.model, multi_model: this.multi || undefined, approval_mode: this.approval,
        network: this.execution === 'host' ? undefined : this.network, execution: this.hasExecution() ? this.execution : undefined,
        image: this.image || undefined, prompt: this.prompt || undefined,
        mounts: this.mounts.filter((m) => m.host.trim()).map((m) => ({ host: m.host.trim(), container: m.container.trim() || undefined, mode: m.mode })),
      });
      this.ref.close(true);
    } catch (e) {
      this.error.set(errMsg(e));
    } finally {
      this.busy.set(false);
    }
  }
}
