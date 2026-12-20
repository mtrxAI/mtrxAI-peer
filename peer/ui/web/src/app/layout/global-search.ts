import { Component, computed, inject, signal } from '@angular/core';
import { Router } from '@angular/router';
import { MatAutocompleteModule } from '@angular/material/autocomplete';
import { MatIconModule } from '@angular/material/icon';
import { StatusStore } from '../core/status.store';
import { modelMatches, unifiedModels } from '../core/model-index';
import { displayClusterName } from '../core/format';

interface Hit { kind: string; icon: string; label: string; detail: string; route: string; query?: Record<string, string>; }

/** One search box for everything this peer knows: models, peers, servers, clusters, swarms. */
@Component({
  selector: 'app-global-search',
  imports: [MatAutocompleteModule, MatIconModule],
  template: `
    <div class="box">
      <mat-icon svgIcon="search" />
      <input type="search" placeholder="Search models, peers, servers, clusters…" [value]="q()" (input)="q.set($any($event.target).value)"
             [matAutocomplete]="auto" aria-label="Search" />
    </div>
    <mat-autocomplete #auto="matAutocomplete" (optionSelected)="go($event.option.value)" class="search-panel">
      @for (h of hits(); track h.kind + h.label) {
        <mat-option [value]="h">
          <mat-icon [svgIcon]="h.icon" />
          <span class="l">{{ h.label }}</span>
          <span class="d">{{ h.detail }}</span>
        </mat-option>
      }
      @if (q().trim().length >= 2 && !hits().length) { <mat-option disabled>No matches</mat-option> }
    </mat-autocomplete>
  `,
  styles: `
    .box { display: flex; align-items: center; gap: 8px; height: 40px; padding: 0 14px; border-radius: 20px; background: var(--app-card); border: 1px solid var(--app-border); }
    .box:focus-within { border-color: var(--mat-sys-primary); }
    .box mat-icon { width: 20px; height: 20px; color: var(--app-muted); }
    input { flex: 1; min-width: 0; background: none; border: 0; outline: none; color: inherit; font: var(--mat-sys-body-large); }
    .l { margin-right: 8px; }
    .d { color: var(--app-muted); font: var(--mat-sys-body-small); }
  `,
})
export class GlobalSearch {
  private store = inject(StatusStore);
  private router = inject(Router);
  readonly q = signal('');

  readonly hits = computed<Hit[]>(() => {
    const q = this.q().trim();
    if (q.length < 2) return [];
    const ql = q.toLowerCase();
    const s = this.store.status();
    const out: Hit[] = [];
    for (const m of unifiedModels(s).filter((e) => modelMatches(e.model, q)).slice(0, 8)) {
      out.push({ kind: 'model', icon: 'deployed_code', label: m.name, detail: m.origins.map((o) => o.short).join(' · '), route: '/models', query: { q: m.name } });
    }
    for (const c of this.store.clusters().filter((c) => (displayClusterName(c.name) + c.cluster_id).toLowerCase().includes(ql)).slice(0, 3)) {
      out.push({ kind: 'cluster', icon: 'hub', label: displayClusterName(c.name), detail: 'Cluster', route: '/clusters', query: { focus: c.cluster_id } });
    }
    for (const w of this.store.swarms().filter((w) => ((w.name || '') + w.swarm_id).toLowerCase().includes(ql)).slice(0, 3)) {
      out.push({ kind: 'swarm', icon: 'bubble_chart', label: w.name || w.swarm_id.slice(0, 8), detail: 'Swarm', route: '/swarms', query: { focus: w.swarm_id } });
    }
    for (const srv of this.store.servers().filter((x) => (x.url + x.kind + (x.label || '')).toLowerCase().includes(ql)).slice(0, 3)) {
      out.push({ kind: 'server', icon: 'dns', label: srv.label || srv.kind, detail: srv.url, route: '/servers' });
    }
    for (const p of this.store.peers().filter((p) => p.peer_id.toLowerCase().includes(ql)).slice(0, 4)) {
      out.push({ kind: 'peer', icon: 'person', label: p.peer_id.slice(0, 13) + '…', detail: p.direction + ' peer', route: '/peers', query: { q: p.peer_id } });
    }
    return out;
  });

  go(h: Hit) {
    this.q.set('');
    void this.router.navigate([h.route], { queryParams: h.query });
  }
}
