import { Component, computed, inject, input } from '@angular/core';
import { MatButtonModule } from '@angular/material/button';
import { MatIconModule } from '@angular/material/icon';
import { StatusStore } from '../core/status.store';
import { Notify } from '../core/notify';
import { ConnectionOffer, ModelStartOffer } from '../core/types';
import { formatMb, formatRelative, shortId } from '../core/format';
import { RouterLink } from '@angular/router';

/** Incoming model-start and inference-connection requests with Accept / Reject. */
@Component({
  selector: 'app-offers-panel',
  imports: [MatButtonModule, MatIconModule, RouterLink],
  template: `
    @for (o of modelOffers(); track o.req_id) {
      <div class="offer">
        <mat-icon svgIcon="download" class="k" />
        <div class="grow">
          <div class="t">Run <b>{{ o.model }}</b>{{ o.run_on_requester ? ' on this machine' : '' }}</div>
          <div class="m">From {{ short(o.requested_by) }} · {{ where(o) }} · ~{{ mb(o.estimated_vram_mb) }} VRAM · {{ rel(o.received_at_unix) }}</div>
        </div>
        <button mat-stroked-button (click)="respondModel(o, false)">Reject</button>
        <button mat-flat-button (click)="respondModel(o, true)">Accept</button>
      </div>
    }
    @for (o of connOffers(); track o.req_id) {
      <div class="offer">
        <mat-icon svgIcon="cable" class="k" />
        <div class="grow">
          <div class="t">Inference connection for <b>{{ o.model }}</b></div>
          <div class="m">From {{ short(o.requested_by) }} · {{ where(o) }} · {{ rel(o.received_at_unix) }}</div>
        </div>
        <button mat-stroked-button (click)="respondConn(o, false)">Reject</button>
        <button mat-flat-button (click)="respondConn(o, true)">Accept</button>
      </div>
    }
    @if (!modelOffers().length && !connOffers().length) {
      <div class="none">Nothing waiting. Incoming model and connection requests show up here@if (!compact()) {; you can auto-approve them in <a routerLink="/settings">Settings</a>}.</div>
    }
  `,
  styles: `
    .offer { display: flex; align-items: center; gap: 10px; padding: 10px 0; border-bottom: 1px solid var(--app-border); flex-wrap: wrap; }
    .offer:last-child { border-bottom: 0; }
    .k { color: var(--app-warn); }
    .grow { flex: 1 1 200px; min-width: 0; }
    .t { font: var(--mat-sys-body-medium); word-break: break-word; }
    .m { font: var(--mat-sys-body-small); color: var(--app-muted); }
    .none { color: var(--app-muted); font: var(--mat-sys-body-small); padding: 8px 0; }
  `,
})
export class OffersPanel {
  readonly compact = input(false, { transform: (v: unknown) => v !== false });
  private store = inject(StatusStore);
  private notify = inject(Notify);
  readonly modelOffers = computed(() => { const s = this.store.status(); return s && !s.auto_approve_run_model_request ? s.incoming_model_offers ?? [] : []; });
  readonly connOffers = computed(() => { const s = this.store.status(); return s && !s.auto_approve_inference_connections ? s.incoming_connection_offers ?? [] : []; });
  short = (id: string) => shortId(id);
  mb = formatMb;
  rel = formatRelative;
  where(o: { cluster_id?: string; swarm_id?: string }) {
    return o.cluster_id ? 'cluster ' + this.store.clusterLabel(o.cluster_id) : (o as ModelStartOffer).swarm_id ? 'swarm ' + this.store.swarmLabel((o as ModelStartOffer).swarm_id) : 'network';
  }
  respondModel(o: ModelStartOffer, accept: boolean) {
    void this.notify.run(() => this.store.respondModelOffer(o.req_id, accept, o.cluster_id), accept ? 'Accepted: the model will start here' : 'Request rejected');
  }
  respondConn(o: ConnectionOffer, accept: boolean) {
    void this.notify.run(() => this.store.respondConnectionOffer(o.req_id, accept, o.cluster_id), accept ? 'Connection accepted' : 'Connection rejected');
  }
}
