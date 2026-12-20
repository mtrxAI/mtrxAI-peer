import { Component, OnInit, computed, inject, input, signal } from '@angular/core';
import { MatCardModule } from '@angular/material/card';
import { MatButtonModule } from '@angular/material/button';
import { MatIconModule } from '@angular/material/icon';
import { MatChipsModule } from '@angular/material/chips';
import { MatSlideToggleModule } from '@angular/material/slide-toggle';
import { MatTooltipModule } from '@angular/material/tooltip';
import { MatMenuModule } from '@angular/material/menu';
import { StatusStore } from '../../core/status.store';
import { Notify } from '../../core/notify';
import { ModelEntry } from '../../core/types';
import { UnifiedModel, capabilities, capabilityBadge, modelMatches, runtimeBadge, unifiedModels } from '../../core/model-index';
import { displayClusterName, formatModelSize } from '../../core/format';
import { PageHeader } from '../../shared/page-header';
import { Pill } from '../../shared/pill';
import { EmptyState } from '../../shared/empty-state';
import { ModelActions } from '../../shared/model-actions';

type Scope = 'all' | 'local' | 'network' | 'hidden';

@Component({
  selector: 'app-models',
  imports: [MatCardModule, MatButtonModule, MatIconModule, MatChipsModule, MatSlideToggleModule, MatTooltipModule, MatMenuModule, PageHeader, Pill, EmptyState, ModelActions],
  templateUrl: './models.html',
  styleUrl: './models.scss',
})
export class ModelsPage implements OnInit {
  readonly store = inject(StatusStore);
  private notify = inject(Notify);
  readonly q = input<string>();
  readonly search = signal('');
  readonly scope = signal<Scope>('all');
  readonly open = signal<Record<string, boolean>>({});
  readonly raw = signal<Record<string, boolean>>({});
  runtime = runtimeBadge;
  cap = capabilityBadge;

  readonly all = computed(() => unifiedModels(this.store.status()));
  readonly list = computed(() => {
    const q = this.search();
    const s = this.scope();
    return this.all().filter((e) => modelMatches(e.model, q) && (s === 'all'
      || (s === 'local' && !!e.localModel) || (s === 'network' && !!e.networkModel) || (s === 'hidden' && !e.visible)));
  });
  readonly counts = computed(() => {
    const a = this.all();
    return { all: a.length, local: a.filter((e) => e.localModel).length, network: a.filter((e) => e.networkModel).length, hidden: a.filter((e) => !e.visible).length };
  });

  ngOnInit() {
    const q = this.q();
    if (q) { this.search.set(q); this.open.set({ [q]: true }); }
  }

  toggle(name: string) { this.open.update((o) => ({ ...o, [name]: !o[name] })); }
  toggleRaw(name: string) { this.raw.update((o) => ({ ...o, [name]: !o[name] })); }

  setVisible(e: UnifiedModel, visible: boolean) {
    void this.notify.run(() => this.store.setModelVisibility(e.name, visible), visible ? e.name + ' is visible again' : e.name + ' hidden from the proxy and not advertised');
  }

  async setAll(visible: boolean) {
    if (!visible && !(await this.notify.confirm({ title: 'Hide every model?', message: 'Hidden models are not offered by this peer’s API and are not advertised to your networks.', confirm: 'Hide all' }))) return;
    void this.notify.run(() => this.store.setAllModelsVisibility(visible), visible ? 'All models visible' : 'All models hidden');
  }

  originIcon(kind: string) { return ({ local: 'computer', cluster: 'hub', swarm: 'bubble_chart' } as Record<string, string>)[kind] || 'cloud'; }

  rows(e: UnifiedModel) {
    const m: ModelEntry = e.model;
    const out: [string, string][] = [];
    const add = (k: string, v: unknown) => { if (v != null && v !== '') out.push([k, String(v)]); };
    const d = m.details || {};
    add('Model ID', m.model);
    add('Family', d.family);
    if (d.families?.length) add('Families', d.families.join(', '));
    add('Parameters', d.parameter_size);
    add('Quantization', d.quantization_level);
    add('Parent model', d.parent_model);
    if (m.size) add('Size', formatModelSize(m.size));
    add('Modified', m.modified_at);
    add('Digest', m.digest);
    add('Description', m.description);
    const caps = capabilities(m);
    if (caps.length) add('Capabilities', caps.join(', '));
    const s = e.localModel?._status;
    if (s) {
      add('Loaded', s.loaded ? 'Yes' : 'No');
      if (s.loaded) { add('Processor', s.processor); if (s.size_vram != null) add('In VRAM', formatModelSize(s.size_vram)); add('Unloads at', s.expires_at); }
    }
    const srv = e.localModel ? this.store.serverFor(e.localModel) : undefined;
    if (srv) add('Server', `${srv.label || srv.kind} · ${srv.url}`);
    const n = e.networkModel;
    if (n) {
      if (n._peer_count != null) add('Peers offering it', n._peer_count);
      if (n._loaded_count != null) add('Loaded on peers', n._loaded_count);
      if (n._clusters?.length) add('Clusters', n._clusters.map((c) => `${displayClusterName(this.store.clusters().find((r) => r.cluster_id === c.cluster_id)?.name)} (${c.peer_count ?? 0} peers, ${c.loaded_count ?? 0} loaded)`).join('; '));
      if (n._swarms?.length) add('Swarms', n._swarms.map((w) => `${this.store.swarmLabel(w.swarm_id)} (${w.peer_count ?? 0} peers, ${w.loaded_count ?? 0} loaded)`).join('; '));
    }
    return out;
  }

  json(e: UnifiedModel) { return JSON.stringify({ local: e.localModel, network: e.networkModel }, null, 2); }
}
