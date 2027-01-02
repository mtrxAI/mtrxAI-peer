import { Component, computed, inject, signal } from '@angular/core';
import { FormsModule } from '@angular/forms';
import { MAT_DIALOG_DATA, MatDialogModule } from '@angular/material/dialog';
import { MatButtonModule } from '@angular/material/button';
import { MatFormFieldModule } from '@angular/material/form-field';
import { MatInputModule } from '@angular/material/input';
import { MatSelectModule } from '@angular/material/select';
import { MatChipsModule } from '@angular/material/chips';
import { MatIconModule } from '@angular/material/icon';
import { MatProgressBarModule } from '@angular/material/progress-bar';
import { StatusStore } from '../core/status.store';
import { Notify } from '../core/notify';
import { CatalogEntry } from '../core/types';
import { enc, errMsg, get } from '../core/api';
import { formatMb, formatModelSize } from '../core/format';
import { modelMatches } from '../core/model-index';

export interface CatalogTarget { mode: 'local' | 'cluster' | 'swarm'; id?: string; name?: string; }

/** Search the Ollama library (or Hugging Face GGUF for inference-cell) and run a model here or on a network. */
@Component({
  selector: 'app-catalog-dialog',
  imports: [FormsModule, MatDialogModule, MatButtonModule, MatFormFieldModule, MatInputModule, MatSelectModule, MatChipsModule, MatIconModule, MatProgressBarModule],
  template: `
    <h2 mat-dialog-title>{{ heading() }}</h2>
    <mat-dialog-content class="stack">
      <p class="muted small">{{ sub() }}</p>
      <mat-form-field class="full"><mat-label>Search models</mat-label>
        <mat-icon matPrefix svgIcon="search" class="pre" />
        <input matInput [ngModel]="q()" (ngModelChange)="q.set($event); queue()" placeholder="e.g. llama3, qwen, gemma" cdkFocusInitial /></mat-form-field>
      @if (source() === 'ollama') {
        <div class="row wrap">
          <span class="small muted">Fits in VRAM:</span>
          <mat-chip-listbox [value]="maxGb()" (change)="maxGb.set($event.value); search()" aria-label="VRAM limit">
            @for (gb of [4, 8, 16, 24, 48]; track gb) { <mat-chip-option [value]="gb">≤ {{ gb }} GB</mat-chip-option> }
          </mat-chip-listbox>
        </div>
      }
      @if (source() === 'huggingface' && data.mode === 'local') {
        <mat-form-field class="full" subscriptSizing="dynamic"><mat-label>Settings for the model, as llama-server flags (optional)</mat-label>
          <input matInput class="mono" [(ngModel)]="flags" autocomplete="off" spellcheck="false" placeholder="-c 32768 -ncmoe 20 --moe-cache-mib 4096" />
          <mat-hint>Saved with the model you run here. You can change them later under Model settings.</mat-hint></mat-form-field>
      }
      @if (busy()) { <mat-progress-bar mode="indeterminate" /> }
      @if (error()) { <p class="error-text small">{{ error() }}</p> }
      <div class="results">
        @for (m of results(); track m.name + (m.repo || '')) {
          <div class="res">
            <div class="grow min0">
              <div class="mono name break">{{ m.name }}</div>
              <div class="small muted ellipsis">{{ m.description || '—' }}</div>
              @if (source() === 'ollama') { <div class="small subtle">{{ size(m.size_bytes) }} · ~{{ mb(m.vram_estimate_mb) }} VRAM</div> }
            </div>
            @if (source() === 'huggingface' && m.quants?.length) {
              <mat-form-field class="dense quant"><mat-label>Quant</mat-label>
                <mat-select [(ngModel)]="m.selectedQuant">@for (qq of m.quants; track qq) { <mat-option [value]="qq">{{ qq }}</mat-option> }</mat-select></mat-form-field>
            }
            <button mat-flat-button (click)="run(m)" [disabled]="running()">{{ data.mode === 'local' ? 'Run here' : 'Request' }}</button>
          </div>
        } @empty {
          @if (!busy() && (q() || maxGb())) { <p class="muted small">No models found.</p> }
        }
      </div>
    </mat-dialog-content>
    <mat-dialog-actions align="end"><button mat-button mat-dialog-close>Close</button></mat-dialog-actions>
  `,
  styles: `
    .pre { width: 20px; height: 20px; margin: 0 6px 0 10px; color: var(--app-muted); }
    .results { display: flex; flex-direction: column; gap: 6px; min-height: 120px; }
    .res { display: flex; align-items: center; gap: 10px; padding: 10px 12px; border: 1px solid var(--app-border); border-radius: 10px; flex-wrap: wrap; }
    .res .name { font-size: 13px; }
    .quant { width: 130px; }
    p { margin: 0; }
  `,
})
export class CatalogDialog {
  readonly data = inject<CatalogTarget>(MAT_DIALOG_DATA);
  private store = inject(StatusStore);
  private notify = inject(Notify);
  readonly q = signal('');
  flags = '';
  readonly maxGb = signal<number | null>(null);
  readonly results = signal<CatalogEntry[]>([]);
  readonly busy = signal(false);
  readonly running = signal(false);
  readonly error = signal('');
  private timer: ReturnType<typeof setTimeout> | null = null;
  size = formatModelSize;
  mb = formatMb;

  readonly source = computed(() => {
    if (this.data.mode !== 'local' || !this.data.id) return 'ollama';
    const srv = this.store.servers().find((s) => s.id === this.data.id);
    if (!srv) return 'ollama';
    if (srv.catalog_source) return srv.catalog_source;
    const cell = ['inference-cell', 'inference_cell'].includes((srv.kind || '').toLowerCase());
    return cell && srv.inference_engine !== 'ollama' ? 'huggingface' : 'ollama';
  });
  readonly heading = computed(() => ({ local: 'Run a model on this machine', cluster: 'Request a model on ' + (this.data.name || 'cluster'), swarm: 'Request a model on ' + (this.data.name || 'swarm') })[this.data.mode]);
  readonly sub = computed(() => {
    if (this.data.mode === 'cluster') return 'A peer in the cluster with enough free VRAM pulls and loads it. Uses credits when you run inference.';
    if (this.data.mode === 'swarm') return 'A swarm peer pulls and loads it. Swarms are P2P and do not use credits.';
    return this.source() === 'huggingface' ? 'Search Hugging Face GGUF models to pull into inference-cell.' : 'Search the Ollama library to pull and warm a model.';
  });

  queue() {
    if (this.timer) clearTimeout(this.timer);
    this.timer = setTimeout(() => this.search(), 350);
  }

  async search() {
    const q = this.q().trim();
    const max = this.maxGb();
    if (!q && !max) { this.results.set([]); return; }
    this.busy.set(true);
    this.error.set('');
    try {
      const params = new URLSearchParams({ limit: '100' });
      if (q) params.set('q', q);
      if (this.source() === 'huggingface') {
        if (this.data.id) params.set('server_id', this.data.id);
        const r = await get<CatalogEntry[]>('/api/client/models/hf-catalog?' + params);
        this.results.set((r || []).map((m) => ({ ...m, selectedQuant: m.default_quant || m.quants?.[0] || 'Q4_K_M' })));
        return;
      }
      if (max) params.set('max_vram_mb', String(max * 1024));
      let res = await get<CatalogEntry[]>('/api/client/models/catalog?' + params);
      if (q) res = res.filter((m) => modelMatches(m as any, q));
      if (q && !/\s/.test(q)) {
        const lookups = q.includes(':') ? [q] : [q, q + ':latest'];
        for (const name of lookups) {
          if (res.some((m) => m.name === name)) continue;
          try { const e = await get<CatalogEntry>('/api/client/models/catalog/' + enc(name)); if (e?.name) res.push(e); } catch { /* not found */ }
        }
        const seen = new Set<string>();
        res = res.filter((m) => m?.name && !seen.has(m.name) && seen.add(m.name));
      }
      this.results.set(res);
    } catch (e) {
      this.error.set(errMsg(e));
      this.results.set([]);
    } finally {
      this.busy.set(false);
    }
  }

  async run(m: CatalogEntry) {
    this.running.set(true);
    try {
      if (this.data.mode === 'local') {
        const body: { model: string; server_id?: string; hf_repo?: string; quant?: string; flags?: string } = { model: m.name || m.repo || '' };
        if (this.data.id) body.server_id = this.data.id;
        if (this.source() === 'huggingface') { body.hf_repo = m.repo || m.name; body.quant = m.selectedQuant || m.default_quant || 'Q4_K_M'; body.flags = this.flags.trim() || undefined; }
        await this.store.runLocal(body);
        this.notify.ok(m.name + ' is being pulled: follow progress in Jobs');
      } else {
        const c = this.data.mode === 'cluster' ? this.store.clusters().find((x) => x.cluster_id === this.data.id) : null;
        if (c && !c.lobby_connected) throw new Error('Cluster is not connected to the lobby');
        const w = this.data.mode === 'swarm' ? this.store.swarms().find((x) => x.swarm_id === this.data.id) : null;
        if (w && !w.p2p_connected) throw new Error('Swarm is not connected');
        await this.store.requestModel(m.name, this.data.mode === 'cluster' ? { cluster_id: this.data.id } : { swarm_id: this.data.id });
        this.notify.ok('Requested ' + m.name);
      }
    } catch (e) {
      this.error.set(errMsg(e));
    } finally {
      this.running.set(false);
    }
  }
}
