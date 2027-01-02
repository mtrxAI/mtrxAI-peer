import { Component, inject, signal } from '@angular/core';
import { NgTemplateOutlet } from '@angular/common';
import { FormsModule } from '@angular/forms';
import { MAT_DIALOG_DATA, MatDialog, MatDialogModule } from '@angular/material/dialog';
import { MatButtonModule } from '@angular/material/button';
import { MatFormFieldModule } from '@angular/material/form-field';
import { MatIconModule } from '@angular/material/icon';
import { MatInputModule } from '@angular/material/input';
import { MatProgressBarModule } from '@angular/material/progress-bar';
import { MatTabsModule } from '@angular/material/tabs';
import { LlmServer } from '../core/types';
import { Notify } from '../core/notify';
import { StatusStore } from '../core/status.store';
import { errMsg } from '../core/api';
import { ALL_MODELS, ServerModelSettings, Settings, SettingsChange, loadSettings, saveSettings, toFlags } from '../core/model-settings';
import { Pill } from '../shared/pill';
import { ModelSettingsDialog } from './model-settings-dialog';

const EXAMPLE = `[*]
; for every model
models-max = 1

[Qwen4-35B-A3B-Q4_K_M]
ctx-size = 32768
n-cpu-moe = 20
moe-cache-mib = 4096

[gemma-4-12b-it-Q4_K_M]
ctx-size = 16384`;

/** Settings of every model of a server, one by one or as the presets file of llama-server. */
@Component({
  selector: 'app-server-models-dialog',
  imports: [NgTemplateOutlet, FormsModule, MatDialogModule, MatButtonModule, MatFormFieldModule, MatIconModule, MatInputModule, MatProgressBarModule, MatTabsModule, Pill],
  template: `
    <h2 mat-dialog-title>Model settings</h2>
    <mat-dialog-content class="stack">
      @if (!info() && !error()) { <mat-progress-bar mode="indeterminate" /> }
      @if (info(); as i) {
        @for (p of i.problems ?? []; track p) { <div class="warnbox small"><mat-icon svgIcon="warning" /><div>{{ p }}</div></div> }
        @if (i.editable) {
          <mat-tab-group animationDuration="0ms">
            <mat-tab label="Models"><div class="tab">
              <div class="max">
                <mat-form-field subscriptSizing="dynamic"><mat-label>Models in memory at once</mat-label>
                  <input matInput type="number" min="1" max="64" [(ngModel)]="max" /></mat-form-field>
                @if (max !== i.models_max) { <button mat-flat-button (click)="save({ models_max: max })" [disabled]="busy() || !max">Save</button> }
                <span class="small muted grow">A request loads the model it names and unloads the one unused for longest. With 1, models never share the GPU. Changing it restarts the engine.</span>
              </div>
              <ng-container [ngTemplateOutlet]="list" />
            </div></mat-tab>
            <mat-tab label="File"><div class="tab">
              <p class="small muted">The same settings in the format of llama-server's <span class="mono">--models-preset</span>: a section per model, named as its file.</p>
              <mat-form-field subscriptSizing="dynamic"><mat-label>models.ini</mat-label>
                <textarea matInput class="mono" rows="14" [(ngModel)]="file" spellcheck="false" [placeholder]="example"></textarea></mat-form-field>
              <div class="row wrap">
                <input #pick type="file" hidden accept=".ini,.conf,.cfg,.txt" (change)="open(pick)" />
                <button mat-stroked-button (click)="pick.click()">Open a file</button>
                <button mat-stroked-button (click)="download()" [disabled]="!file"><mat-icon svgIcon="download" /> Download</button>
                <span class="spacer"></span>
                <button mat-flat-button (click)="save({ file })" [disabled]="busy() || file === i.file">Save file</button>
              </div>
            </div></mat-tab>
          </mat-tab-group>
        } @else {
          <p class="small muted">These come from the command or the presets file this llama.cpp server starts with, and can only be changed there.</p>
          <ng-container [ngTemplateOutlet]="list" />
        }
        <ng-template #list>
          <div class="models">
            @if (i.editable) {
              <div class="m"><div class="grow min0"><div>All models</div><div class="mono small muted break">{{ line(i.all) || 'Automatic' }}</div></div>
                <button mat-icon-button (click)="edit(all)" aria-label="Edit the settings of all models"><mat-icon svgIcon="tune" /></button></div>
            }
            @for (m of i.models; track m.model) {
              <div class="m">
                <div class="grow min0"><div class="mono break">{{ m.model }}</div>
                  <div class="mono small muted break">{{ line(m.settings) || 'No settings of its own' }}</div></div>
                @if (m.status === 'loaded' || m.status === 'sleeping') { <app-pill tone="info" icon="bolt">{{ m.context ? 'Loaded · ' + m.context.toLocaleString() + ' tokens' : 'Loaded' }}</app-pill> }
                @else if (m.status === 'loading') { <app-pill tone="neutral">Loading</app-pill> }
                @else if (m.status === 'failed') { <app-pill tone="bad" icon="error">Failed to load</app-pill> }
                @if (i.editable) { <button mat-icon-button (click)="edit(m.model)" [attr.aria-label]="'Edit the settings of ' + m.model"><mat-icon svgIcon="tune" /></button> }
              </div>
            } @empty { <p class="small muted">No models on this server.</p> }
          </div>
        </ng-template>
      }
      @if (busy()) { <mat-progress-bar mode="indeterminate" /> }
      @if (error()) { <p class="error-text small lines">{{ error() }}</p> }
    </mat-dialog-content>
    <mat-dialog-actions align="end"><button mat-button mat-dialog-close>Close</button></mat-dialog-actions>
  `,
  styles: `
    mat-dialog-content { display: flex; flex-direction: column; gap: 14px; }
    mat-dialog-content > * { flex-shrink: 0; }
    .grow { flex: 1 1 0; }
    textarea.mono, input.mono { font-family: 'Roboto Mono', monospace; font-size: 13px; }
    p { margin: 0; }
    .warnbox { display: flex; align-items: center; gap: 10px; color: var(--app-muted); }
    .warnbox mat-icon { flex: none; }
    .lines { white-space: pre-line; }
    .tab { display: flex; flex-direction: column; gap: 12px; padding-top: 16px; }
    .max { display: flex; align-items: center; gap: 12px; flex-wrap: wrap; }
    .max mat-form-field { width: 210px; }
    .max .grow { min-width: 220px; }
    .models { display: flex; flex-direction: column; gap: 6px; }
    .m { display: flex; align-items: center; gap: 10px; padding: 8px 12px; border: 1px solid var(--app-border); border-radius: 10px; min-height: 40px; }
  `,
})
export class ServerModelsDialog {
  readonly srv = inject<LlmServer>(MAT_DIALOG_DATA);
  private dialog = inject(MatDialog);
  private store = inject(StatusStore);
  private notify = inject(Notify);
  readonly all = ALL_MODELS;
  readonly example = EXAMPLE;
  readonly info = signal<ServerModelSettings | null>(null);
  readonly busy = signal(false);
  readonly error = signal('');
  max = 1;
  file = '';

  constructor() { void this.load(); }

  private show(i: ServerModelSettings) {
    this.info.set(i);
    this.max = i.models_max ?? 1;
    this.file = i.file ?? '';
  }
  private async load() {
    try { this.show(await loadSettings(this.srv.id)); } catch (e) { this.error.set(errMsg(e)); }
  }

  line(s?: Settings) { return toFlags(s ?? {}, this.info()?.options); }

  edit(model: string) {
    this.dialog.open(ModelSettingsDialog, { data: { serverId: this.srv.id, model }, width: '680px', maxWidth: '96vw' })
      .afterClosed().subscribe(() => void this.load());
  }

  async save(change: SettingsChange) {
    this.busy.set(true);
    this.error.set('');
    try {
      this.show(await saveSettings(this.srv.id, change));
      this.notify.ok('Settings saved');
      void this.store.refresh();
    } catch (e) {
      this.error.set(errMsg(e));
    } finally {
      this.busy.set(false);
    }
  }

  async open(input: HTMLInputElement) {
    const f = input.files?.[0];
    input.value = '';
    if (!f) return;
    if (f.size > 48 * 1024) { this.error.set('This file is too long for model settings.'); return; }
    this.file = await f.text();
  }

  download() {
    const a = document.createElement('a');
    a.href = URL.createObjectURL(new Blob([this.file], { type: 'text/plain' }));
    a.download = 'models.ini';
    a.click();
    URL.revokeObjectURL(a.href);
  }
}
