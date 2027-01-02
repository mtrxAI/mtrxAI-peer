import { Component, computed, inject, signal } from '@angular/core';
import { FormsModule } from '@angular/forms';
import { MAT_DIALOG_DATA, MatDialogModule, MatDialogRef } from '@angular/material/dialog';
import { MatButtonModule } from '@angular/material/button';
import { MatButtonToggleModule } from '@angular/material/button-toggle';
import { MatFormFieldModule } from '@angular/material/form-field';
import { MatIconModule } from '@angular/material/icon';
import { MatInputModule } from '@angular/material/input';
import { MatProgressBarModule } from '@angular/material/progress-bar';
import { MatSelectModule } from '@angular/material/select';
import { StatusStore } from '../core/status.store';
import { Notify } from '../core/notify';
import { errMsg } from '../core/api';
import { ALL_MODELS, ServerModelSettings, SettingOption, Settings, fromFlags, loadSettings, saveSettings, toFlags } from '../core/model-settings';

export interface ModelSettingsTarget { serverId: string; /** `*` for what all models share. */ model: string; }

/** What people change most; the other options are added one by one. */
const COMMON: [string, string][] = [
  ['ctx-size', 'Context size (tokens)'], ['n-gpu-layers', 'Layers on the GPU'],
  ['n-cpu-moe', 'MoE layers in RAM'], ['moe-cache-mib', 'MoE cache on the GPU (MiB)'],
  ['cache-type-k', 'Context cache type (keys)'], ['cache-type-v', 'Context cache type (values)'],
  ['flash-attn', 'Flash attention'], ['parallel', 'Requests at the same time'],
];

/** Settings of one model of an icell, as a form or as llama-server flags. Read-only for llama.cpp. */
@Component({
  selector: 'app-model-settings-dialog',
  imports: [FormsModule, MatDialogModule, MatButtonModule, MatButtonToggleModule, MatFormFieldModule, MatIconModule, MatInputModule, MatProgressBarModule, MatSelectModule],
  template: `
    <h2 mat-dialog-title>{{ all ? 'Settings for all models' : 'Model settings' }}</h2>
    <mat-dialog-content class="stack">
      @if (!all) { <div class="mono break">{{ data.model }}</div> }
      @if (!info() && !error()) { <mat-progress-bar mode="indeterminate" /> }
      @if (info(); as i) {
        @if (model(); as m) {
          <p class="small muted">{{ state(m.status) }}@if (m.context) { · context of {{ m.context.toLocaleString() }} tokens }</p>
          @if (m.status === 'failed' && !waiting()) { <p class="error-text small">The last attempt to load this model failed{{ m.exit_code != null ? ' (exit code ' + m.exit_code + ')' : '' }}. Usual causes are a wrong value or not enough memory; the container log has the details.</p> }
        } @else if (all) {
          <p class="small muted">A model's own settings win over these.</p>
        }
        @if (i.editable) {
          <mat-button-toggle-group [value]="mode()" #how="matButtonToggleGroup" (change)="switchTo($event.value); how.value = mode()" hideSingleSelectionIndicator aria-label="How to edit">
            <mat-button-toggle value="form">Form</mat-button-toggle><mat-button-toggle value="flags">Flags</mat-button-toggle>
          </mat-button-toggle-group>
          @if (mode() === 'form') {
            <div class="grid">
              @for (c of common(); track c.option.key) {
                <mat-form-field subscriptSizing="dynamic" floatLabel="always"><mat-label>{{ c.label }}</mat-label>
                  @if (c.option.choices?.length) {
                    <mat-select [ngModel]="values()[c.option.key] ?? ''" (ngModelChange)="set(c.option.key, $event)" [placeholder]="inherited(c.option.key)">
                      <mat-option value="">{{ inherited(c.option.key) }}</mat-option>
                      @for (v of c.option.choices; track v) { <mat-option [value]="v">{{ v }}</mat-option> }
                    </mat-select>
                  } @else {
                    <input matInput [ngModel]="values()[c.option.key] ?? ''" (ngModelChange)="set(c.option.key, $event)" autocomplete="off"
                      [attr.inputmode]="c.option.kind === 'int' ? 'numeric' : null" [placeholder]="inherited(c.option.key)" />
                  }
                  @if (c.option.help !== c.label) { <mat-hint>{{ c.option.help }}</mat-hint> }
                </mat-form-field>
              }
            </div>
            @for (o of extra(); track o.key) {
              <div class="extra">
                <mat-form-field class="grow" subscriptSizing="dynamic"><mat-label>{{ o.key }}</mat-label>
                  @if (choices(o); as list) {
                    <mat-select [ngModel]="values()[o.key]" (ngModelChange)="set(o.key, $event, true)">@for (v of list; track v) { <mat-option [value]="v">{{ v }}</mat-option> }</mat-select>
                  } @else {
                    <input matInput [ngModel]="values()[o.key]" (ngModelChange)="set(o.key, $event, true)" autocomplete="off" />
                  }
                  <mat-hint>{{ o.help }}</mat-hint>
                </mat-form-field>
                <button mat-icon-button (click)="set(o.key, '')" [attr.aria-label]="'Remove ' + o.key"><mat-icon svgIcon="delete" /></button>
              </div>
            }
            <mat-form-field subscriptSizing="dynamic"><mat-label>Add another setting</mat-label>
              <mat-select [value]="null" (selectionChange)="addOption($event.value); $event.source.value = null">
                @for (o of unused(); track o.key) { <mat-option [value]="o"><span class="mono">{{ o.key }}</span> <span class="small muted">{{ o.help }}</span></mat-option> }
              </mat-select>
            </mat-form-field>
          } @else {
            <mat-form-field subscriptSizing="dynamic"><mat-label>llama-server flags</mat-label>
              <textarea matInput class="mono" rows="5" [(ngModel)]="flags" spellcheck="false" placeholder="-c 32768 -ncmoe 20 --moe-cache-mib 4096"></textarea>
              <mat-hint>Flags that could store or expose conversations are refused.</mat-hint>
            </mat-form-field>
          }
          @if (model()?.running; as r) { <div><div class="small muted">Loaded with</div><div class="mono small break">{{ line(r) }}</div></div> }
          @if (loaded()) { <p class="small muted">Saving changed settings unloads this model and stops what it is answering. The next request loads it again.</p> }
        } @else if (model(); as m) {
          <dl class="kv">@for (r of entries(m.settings); track r[0]) { <dt>{{ r[0] }}</dt><dd class="mono">{{ r[1] }}</dd> }</dl>
          @if (!entries(m.settings).length) { <p class="small muted">This server does not tell with which settings the model runs.</p> }
          <p class="small muted">To change them, edit the command or the presets file this llama.cpp server starts with.</p>
        } @else { <p class="small muted">The server does not list this model.</p> }
      }
      @if (waiting()) { <mat-progress-bar mode="indeterminate" /><p class="small muted">Loading the model with the new settings…</p> }
      @if (error()) { <p class="error-text small lines">{{ error() }}</p> }
    </mat-dialog-content>
    <mat-dialog-actions align="end">
      <button mat-button mat-dialog-close>{{ info()?.editable ? 'Cancel' : 'Close' }}</button>
      @if (info()?.editable) {
        @if (all) { <button mat-flat-button (click)="save(false)" [disabled]="busy()">Save</button> }
        @else {
          <button mat-stroked-button (click)="save(false)" [disabled]="busy()">Save</button>
          <button mat-flat-button (click)="save(true)" [disabled]="busy()">Save and load</button>
        }
      }
    </mat-dialog-actions>
  `,
  styles: `
    mat-dialog-content { display: flex; flex-direction: column; gap: 14px; }
    mat-dialog-content > * { flex-shrink: 0; }
    .grow { flex: 1 1 0; }
    textarea.mono, input.mono { font-family: 'Roboto Mono', monospace; font-size: 13px; }
    p { margin: 0; }
    .lines { white-space: pre-line; }
    .grid { display: grid; grid-template-columns: repeat(auto-fit, minmax(220px, 1fr)); gap: 16px 12px; align-items: start; }
    .extra { display: flex; align-items: center; gap: 6px; }
    mat-button-toggle-group { align-self: flex-start; }
  `,
})
export class ModelSettingsDialog {
  readonly data = inject<ModelSettingsTarget>(MAT_DIALOG_DATA);
  private store = inject(StatusStore);
  private notify = inject(Notify);
  private ref = inject(MatDialogRef<ModelSettingsDialog>);
  readonly all = this.data.model === ALL_MODELS;
  readonly info = signal<ServerModelSettings | null>(null);
  readonly values = signal<Settings>({});
  readonly mode = signal<'form' | 'flags'>('form');
  readonly busy = signal(false);
  readonly waiting = signal(false);
  readonly error = signal('');
  flags = '';

  readonly options = computed(() => this.info()?.options ?? []);
  readonly model = computed(() => this.info()?.models.find((m) => m.model === this.data.model));
  readonly loaded = computed(() => ['loaded', 'loading', 'sleeping'].includes(this.model()?.status ?? ''));
  readonly common = computed(() => COMMON.flatMap(([key, label]) => {
    const option = this.options().find((o) => o.key === key);
    return option ? [{ label, option }] : [];
  }));
  private rest = computed(() => this.options().filter((o) => !COMMON.some(([k]) => k === o.key)));
  readonly extra = computed(() => this.rest().filter((o) => o.key in this.values()));
  readonly unused = computed(() => this.rest().filter((o) => !(o.key in this.values())));

  constructor() {
    void this.load();
    this.ref.afterClosed().subscribe(() => this.waiting.set(false));
  }

  private async load() {
    try {
      const i = await loadSettings(this.data.serverId);
      this.info.set(i);
      this.values.set({ ...(this.all ? i.all : this.model()?.settings) });
    } catch (e) {
      this.error.set(errMsg(e));
    }
  }

  state(s: string) { return ({ loaded: 'Loaded', loading: 'Loading', sleeping: 'Loaded, idle', failed: 'Not loaded' } as Record<string, string>)[s] ?? 'Not loaded'; }
  entries(s: Settings) { return Object.entries(s); }
  line(s: Settings) { return toFlags(s, this.options()); }
  choices(o: SettingOption) { return o.choices?.length ? o.choices : o.kind === 'bool' || o.kind === 'flag' ? ['true', 'false'] : null; }

  /** What applies when the field is left empty. */
  inherited(key: string) {
    const v = (this.all ? undefined : this.info()?.all?.[key]) ?? this.info()?.defaults?.[key];
    return v != null ? `Default: ${v}` : 'Automatic';
  }

  set(key: string, value: string, keepEmpty = false) {
    this.values.update((v) => {
      const next = { ...v, [key]: String(value) };
      if (!value && !keepEmpty) delete next[key];
      return next;
    });
  }
  addOption(o: SettingOption | null) { if (o) this.set(o.key, o.choices?.[0] ?? (o.kind === 'bool' || o.kind === 'flag' ? 'true' : ''), true); }

  switchTo(mode: 'form' | 'flags') {
    this.error.set('');
    try {
      if (mode === 'flags') this.flags = toFlags(this.values(), this.options());
      else this.values.set(fromFlags(this.flags, this.options()));
      this.mode.set(mode);
    } catch (e) {
      this.error.set(errMsg(e));
    }
  }

  async save(load: boolean) {
    this.busy.set(true);
    this.error.set('');
    const { serverId, model } = this.data;
    try {
      this.info.set(await saveSettings(serverId, this.mode() === 'flags' ? { model, flags: this.flags } : { model, settings: this.values() }));
      if (load) {
        await this.store.modelAction(model, 'load');
        if (!(await this.wait())) return;
      }
      void this.store.refresh();
      this.notify.ok(load ? model + ' is loaded with these settings' : 'Settings saved');
      this.ref.close(true);
    } catch (e) {
      this.error.set(errMsg(e));
    } finally {
      this.busy.set(false);
      this.waiting.set(false);
    }
  }

  /** Until the model is loaded; false when it failed or the dialog was closed. */
  private async wait(): Promise<boolean> {
    this.waiting.set(true);
    while (this.waiting()) {
      await new Promise((r) => setTimeout(r, 1000));
      if (!this.waiting()) break;
      this.info.set(await loadSettings(this.data.serverId));
      const status = this.model()?.status;
      if (status === 'loaded') return true;
      if (status !== 'loading') {
        if (status !== 'failed') this.error.set('The model was unloaded before it was ready.');
        break;
      }
    }
    return false;
  }
}
