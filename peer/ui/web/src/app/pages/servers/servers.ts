import { Component, computed, inject, signal } from '@angular/core';
import { FormsModule } from '@angular/forms';
import { MatDialog } from '@angular/material/dialog';
import { MatCardModule } from '@angular/material/card';
import { MatButtonModule } from '@angular/material/button';
import { MatIconModule } from '@angular/material/icon';
import { MatMenuModule } from '@angular/material/menu';
import { MatSlideToggleModule } from '@angular/material/slide-toggle';
import { MatTooltipModule } from '@angular/material/tooltip';
import { MatExpansionModule } from '@angular/material/expansion';
import { StatusStore } from '../../core/status.store';
import { Notify } from '../../core/notify';
import { LlmServer } from '../../core/types';
import { capabilityBadge, modelMatches, runtimeBadge } from '../../core/model-index';
import { PageHeader } from '../../shared/page-header';
import { Pill } from '../../shared/pill';
import { EmptyState } from '../../shared/empty-state';
import { JobsList } from '../../shared/jobs-list';
import { ModelActions } from '../../shared/model-actions';
import { AddServerDialog } from '../../dialogs/add-server-dialog';
import { EditServerDialog } from '../../dialogs/edit-server-dialog';
import { CatalogDialog } from '../../dialogs/catalog-dialog';

@Component({
  selector: 'app-servers',
  imports: [FormsModule, MatCardModule, MatButtonModule, MatIconModule, MatMenuModule, MatSlideToggleModule, MatTooltipModule, MatExpansionModule,
    PageHeader, Pill, EmptyState, JobsList, ModelActions],
  templateUrl: './servers.html',
  styleUrl: './servers.scss',
})
export class ServersPage {
  readonly store = inject(StatusStore);
  private dialog = inject(MatDialog);
  private notify = inject(Notify);
  readonly filter = signal<Record<string, string>>({});
  runtime = runtimeBadge;
  cap = capabilityBadge;

  readonly servers = computed(() => this.store.servers().slice().sort((a, b) => Number(b.attached) - Number(a.attached) || a.order - b.order));

  modelsOf(srv: LlmServer) {
    const q = this.filter()[srv.id] || '';
    return this.store.localModels().filter((m) => String(m._source_server ?? '') === String(srv.id) && modelMatches(m, q));
  }
  loadedCount(srv: LlmServer) {
    return this.store.localModels().filter((m) => String(m._source_server ?? '') === String(srv.id) && m._status?.loaded).length;
  }
  setFilter(id: string, v: string) { this.filter.update((f) => ({ ...f, [id]: v })); }

  add() { this.dialog.open(AddServerDialog, { width: '760px', maxWidth: '96vw' }); }
  edit(srv: LlmServer) { this.dialog.open(EditServerDialog, { data: srv, width: '480px' }); }
  runModel(srv: LlmServer) { this.dialog.open(CatalogDialog, { data: { mode: 'local', id: srv.id }, width: '760px', maxWidth: '96vw' }); }

  attach(srv: LlmServer) { void this.notify.run(() => this.store.attachServer(srv.id), 'Attached'); }
  detach(srv: LlmServer) { void this.notify.run(() => this.store.detachServer(srv.id), 'Detached: its models are no longer used'); }
  share(srv: LlmServer, on: boolean) {
    void this.notify.run(() => this.store.setAdvertise(srv.id, on), on ? 'Models shared with your clusters and swarms' : 'Server is now local-only');
  }
  async remove(srv: LlmServer) {
    if (!(await this.notify.confirm({ title: 'Remove this server?', message: srv.url + ' is forgotten by this peer. Nothing is deleted on the server itself.', confirm: 'Remove', danger: true }))) return;
    void this.notify.run(() => this.store.removeServer(srv.id), 'Server removed');
  }
}
