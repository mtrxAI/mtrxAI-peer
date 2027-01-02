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
import { MatProgressBarModule } from '@angular/material/progress-bar';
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
import { ServerModelsDialog } from '../../dialogs/server-models-dialog';
import { showsSettings } from '../../core/model-settings';
import { RunCellDialog } from '../../dialogs/run-cell-dialog';
import { CellStore, runtimeName } from '../../core/cell.store';

@Component({
  selector: 'app-servers',
  imports: [FormsModule, MatCardModule, MatButtonModule, MatIconModule, MatMenuModule, MatSlideToggleModule, MatTooltipModule, MatExpansionModule, MatProgressBarModule,
    PageHeader, Pill, EmptyState, JobsList, ModelActions],
  templateUrl: './servers.html',
  styleUrl: './servers.scss',
})
export class ServersPage {
  readonly store = inject(StatusStore);
  readonly cell = inject(CellStore);
  private dialog = inject(MatDialog);
  private notify = inject(Notify);
  readonly filter = signal<Record<string, string>>({});
  runtime = runtimeBadge;
  cap = capabilityBadge;
  runtimeName = runtimeName;
  /** One cell at a time, and not from a phone. */
  readonly canRunCell = computed(() => {
    const i = this.cell.info();
    return !this.store.mobile && !!i?.supported && !i.cell && !i.job.running;
  });

  constructor() { void this.cell.refresh(); }

  /** The container of this server, when this peer runs it. */
  isCell(srv: LlmServer) { return ['inference-cell', 'inference_cell', 'cell', 'icell'].includes(srv.kind.toLowerCase()); }

  cellOf(srv: LlmServer) {
    const c = this.cell.info()?.cell;
    return c?.server_id === srv.id ? c : null;
  }
  runCell() { this.dialog.open(RunCellDialog, { width: '560px', maxWidth: '96vw' }); }
  startCell() { void this.notify.run(() => this.cell.start()); }
  stopCell() { void this.notify.run(() => this.cell.stop(), 'icell stopped'); }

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
  readonly showsSettings = showsSettings;
  modelSettings(srv: LlmServer) { this.dialog.open(ServerModelsDialog, { data: srv, width: '760px', maxWidth: '96vw' }); }
  runModel(srv: LlmServer) { this.dialog.open(CatalogDialog, { data: { mode: 'local', id: srv.id }, width: '760px', maxWidth: '96vw' }); }

  attach(srv: LlmServer) { void this.notify.run(() => this.store.attachServer(srv.id), 'Attached'); }
  detach(srv: LlmServer) { void this.notify.run(() => this.store.detachServer(srv.id), 'Detached: its models are no longer used'); }
  share(srv: LlmServer, on: boolean) {
    void this.notify.run(() => this.store.setAdvertise(srv.id, on), on ? 'Models shared with your clusters and swarms' : 'Server is now local-only');
  }
  async remove(srv: LlmServer) {
    if (!(await this.notify.confirm({ title: 'Remove this server?', message: this.cellOf(srv)
      ? 'The icell container is deleted. Its models stay on this computer, for the next icell you run with the same container runtime.'
      : srv.url + ' is forgotten by this peer. Nothing is deleted on the server itself.', confirm: 'Remove', danger: true }))) return;
    await this.notify.run(() => this.store.removeServer(srv.id), 'Server removed');
    void this.cell.refresh();
  }
}
