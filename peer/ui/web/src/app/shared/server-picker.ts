import { Component, inject, input, signal } from '@angular/core';
import { FormsModule } from '@angular/forms';
import { MatFormFieldModule } from '@angular/material/form-field';
import { MatInputModule } from '@angular/material/input';
import { MatSelectModule } from '@angular/material/select';
import { MatCheckboxModule } from '@angular/material/checkbox';
import { MatButtonModule } from '@angular/material/button';
import { MatIconModule } from '@angular/material/icon';
import { MatProgressBarModule } from '@angular/material/progress-bar';
import { MatTooltipModule } from '@angular/material/tooltip';
import { StatusStore } from '../core/status.store';
import { Notify } from '../core/notify';
import { ScannedServer } from '../core/types';
import { errMsg } from '../core/api';

export const SERVER_KINDS = [
  { id: 'ollama', label: 'Ollama', url: 'http://127.0.0.1:11434' },
  { id: 'inference-cell', label: 'mtrxAI inference-cell', url: 'https://127.0.0.1:8443' },
  { id: 'vllm', label: 'vLLM', url: 'http://127.0.0.1:8000' },
  { id: 'llamacpp', label: 'llama.cpp', url: 'http://127.0.0.1:8080' },
  { id: 'lmstudio', label: 'LM Studio', url: 'http://127.0.0.1:1234' },
  { id: 'localai', label: 'LocalAI', url: 'http://127.0.0.1:8080' },
  { id: 'tgi', label: 'TGI', url: 'http://127.0.0.1:8000' },
  { id: 'tensorrt', label: 'TensorRT', url: 'http://127.0.0.1:8000' },
  { id: 'sglang', label: 'SGLang', url: 'http://127.0.0.1:30000' },
  { id: 'custom', label: 'Custom OpenAI-compatible endpoint', url: 'https://api.example.com' },
];

interface CustomModel { id: string; name: string; url: string; toolCalling: boolean; vision: boolean; }

/** Discover LLM servers on the network or add one by URL. */
@Component({
  selector: 'app-server-picker',
  imports: [FormsModule, MatFormFieldModule, MatInputModule, MatSelectModule, MatCheckboxModule, MatButtonModule, MatIconModule, MatProgressBarModule, MatTooltipModule],
  template: `
    <section>
      <div class="row between">
        <div class="label">Found on this machine / network</div>
        <button mat-button (click)="store.scanLlm()" [disabled]="store.scan().scanning"><mat-icon svgIcon="wifi_find" /> {{ store.scan().scanning ? 'Scanning…' : 'Scan again' }}</button>
      </div>
      @if (store.scan().scanning) { <mat-progress-bar mode="indeterminate" /> }
      <div class="found">
        @for (srv of store.scan().servers; track srv.url) {
          <div class="srv" [class.on]="store.isScanAttached(srv)">
            <mat-icon svgIcon="dns" />
            <div class="grow min0">
              <div class="n">{{ srv.kind }}</div>
              <div class="mono small muted ellipsis">{{ srv.url }}</div>
              <div class="small subtle">{{ srv.model_count }} models · {{ srv.latency_ms }} ms</div>
            </div>
            @if (store.isScanAttached(srv)) { <span class="ok-text small row"><mat-icon svgIcon="check_circle" /> Attached</span> }
            @else { <button mat-stroked-button (click)="attach(srv)">Attach</button> }
          </div>
        } @empty {
          @if (!store.scan().scanning) { <p class="muted small">No servers found. Start Ollama, llama.cpp or another server, or add one by URL below.</p> }
        }
      </div>
    </section>

    <section class="manual">
      <div class="label">Add by URL</div>
      <div class="grid3">
        <mat-form-field><mat-label>Type</mat-label>
          <mat-select [(ngModel)]="kind" (selectionChange)="onKind()">
            @for (k of kinds; track k.id) { <mat-option [value]="k.id">{{ k.label }}</mat-option> }
          </mat-select>
        </mat-form-field>
        <mat-form-field><mat-label>URL</mat-label><input matInput class="mono" [(ngModel)]="url" /></mat-form-field>
        <mat-form-field><mat-label>Label (optional)</mat-label><input matInput [(ngModel)]="label" /></mat-form-field>
      </div>
      @if (kind === 'custom') {
        <mat-form-field class="full"><mat-label>API key (optional)</mat-label><input matInput type="password" [(ngModel)]="apiKey" autocomplete="off" /></mat-form-field>
        <div class="label">Models served by this endpoint</div>
        @for (m of models; track $index) {
          <div class="cm">
            <mat-form-field><mat-label>Model id</mat-label><input matInput class="mono" [(ngModel)]="m.id" required /></mat-form-field>
            <mat-form-field><mat-label>Display name</mat-label><input matInput [(ngModel)]="m.name" /></mat-form-field>
            <mat-form-field><mat-label>Path override</mat-label><input matInput class="mono" [(ngModel)]="m.url" /></mat-form-field>
            <mat-checkbox [(ngModel)]="m.toolCalling">Tools</mat-checkbox>
            <mat-checkbox [(ngModel)]="m.vision">Vision</mat-checkbox>
            <button mat-icon-button (click)="models.splice($index, 1)" [disabled]="models.length === 1" matTooltip="Remove model"><mat-icon svgIcon="close" /></button>
          </div>
        }
        <button mat-button (click)="models.push(blank())"><mat-icon svgIcon="add" /> Add model</button>
      }
      <div><button mat-flat-button (click)="add()" [disabled]="busy() || !url.trim()">{{ busy() ? 'Adding…' : (attachOnAdd() ? 'Add and attach' : 'Add server') }}</button></div>
      @if (error()) { <p class="error-text small">{{ error() }}</p> }
    </section>
  `,
  styles: `
    :host { display: flex; flex-direction: column; gap: 20px; }
    section { display: flex; flex-direction: column; gap: 8px; }
    .found { display: grid; gap: 8px; }
    .srv { display: flex; align-items: center; gap: 12px; padding: 10px 12px; border: 1px solid var(--app-border); border-radius: 10px; background: var(--mat-sys-surface-container-low); }
    .srv.on { border-color: rgba(52,211,153,.35); }
    .srv .grow { flex: 1; }
    .srv .n { font: var(--mat-sys-title-small); text-transform: capitalize; }
    .srv mat-icon { color: var(--app-muted); }
    .ok-text mat-icon { width: 18px; height: 18px; color: var(--app-good); }
    .grid3 { display: grid; grid-template-columns: 200px 1fr 1fr; gap: 8px; }
    .cm { display: grid; grid-template-columns: 1fr 1fr 1fr auto auto auto; gap: 8px; align-items: center; }
    p { margin: 0; }
    @media (max-width: 720px) { .grid3, .cm { grid-template-columns: 1fr; } }
  `,
})
export class ServerPicker {
  readonly store = inject(StatusStore);
  private notify = inject(Notify);
  readonly attachOnAdd = input(false);
  readonly kinds = SERVER_KINDS;
  kind = 'ollama';
  url = SERVER_KINDS[0].url;
  label = '';
  apiKey = '';
  models: CustomModel[] = [this.blank()];
  readonly busy = signal(false);
  readonly error = signal('');

  constructor() {
    if (!this.store.scan().servers.length && !this.store.scan().scanning) void this.store.scanLlm();
  }

  blank(): CustomModel { return { id: '', name: '', url: '', toolCalling: true, vision: false }; }

  onKind() {
    const known = SERVER_KINDS.map((k) => k.url);
    if (!this.url.trim() || known.includes(this.url.trim())) this.url = SERVER_KINDS.find((k) => k.id === this.kind)?.url ?? '';
  }

  attach(srv: ScannedServer) {
    void this.notify.run(() => this.store.attachScanned(srv), 'Attached ' + srv.kind);
  }

  async add() {
    this.error.set('');
    const payload: Record<string, unknown> = { kind: this.kind, url: this.url.trim(), label: this.label.trim() || null };
    if (this.kind === 'custom') {
      const models = this.models.filter((m) => m.id.trim()).map((m) => ({ id: m.id.trim(), name: m.name.trim() || null, url: m.url.trim() || null, toolCalling: m.toolCalling, vision: m.vision }));
      if (!models.length) { this.error.set('A custom endpoint needs at least one model id.'); return; }
      payload['api_type'] = 'chat-completions';
      payload['models'] = models;
      if (this.apiKey.trim()) payload['api_key'] = this.apiKey.trim();
    }
    this.busy.set(true);
    try {
      await this.store.addServer(payload, this.attachOnAdd());
      this.notify.ok('Server added');
      this.label = '';
      this.apiKey = '';
      this.models = [this.blank()];
    } catch (e) {
      this.error.set(errMsg(e));
    } finally {
      this.busy.set(false);
    }
  }
}
