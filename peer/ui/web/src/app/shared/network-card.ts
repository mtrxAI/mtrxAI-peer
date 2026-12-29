import { Component, computed, inject, input, signal } from '@angular/core';
import { MatDialog } from '@angular/material/dialog';
import { MatCardModule } from '@angular/material/card';
import { MatButtonModule } from '@angular/material/button';
import { MatIconModule } from '@angular/material/icon';
import { MatMenuModule } from '@angular/material/menu';
import { MatSlideToggleModule } from '@angular/material/slide-toggle';
import { MatTooltipModule } from '@angular/material/tooltip';
import { ClusterStatus, SwarmStatus } from '../core/types';
import { StatusStore } from '../core/status.store';
import { Notify } from '../core/notify';
import { attestationRule, clusterCreator, displayClusterName, Tone } from '../core/format';
import { modelMatches, peerSummary } from '../core/model-index';
import { Pill } from './pill';
import { CatalogDialog } from '../dialogs/catalog-dialog';
import { ClusterRulesDialog } from '../dialogs/cluster-rules-dialog';

/** One cluster or swarm: state, connection and job controls, and the models it offers. */
@Component({
  selector: 'app-network-card',
  imports: [MatCardModule, MatButtonModule, MatIconModule, MatMenuModule, MatSlideToggleModule, MatTooltipModule, Pill],
  template: `
    <mat-card appearance="outlined" class="card" [class.focus]="focused()">
      <div class="top">
        <span class="ic" [class]="state().tone"><mat-icon [svgIcon]="kind() === 'cluster' ? 'hub' : 'bubble_chart'" /></span>
        <div class="min0 grow">
          <div class="row wrap"><span class="name">{{ name() }}</span>
            @if (cluster()?.visibility) { <span class="small muted">{{ cluster()!.visibility }}</span> }</div>
          @if (cluster(); as c) { <div class="small muted ellipsis">Created by {{ creator(c) }}{{ c.owned ? ' (your service)' : '' }}</div> }
          <button class="id mono" (click)="notify.copy(id(), 'ID copied')" matTooltip="Copy ID">{{ id() }} <mat-icon svgIcon="content_copy" /></button>
        </div>
        <app-pill [tone]="state().tone" [icon]="state().icon">{{ state().label }}</app-pill>
        <button mat-icon-button [matMenuTriggerFor]="more" aria-label="More actions"><mat-icon svgIcon="more_vert" /></button>
        <mat-menu #more="matMenu" xPosition="before">
          <button mat-menu-item (click)="notify.copy(id(), 'ID copied')"><mat-icon svgIcon="content_copy" /><span>Copy {{ kind() }} ID</span></button>
          @if (cluster()?.owned) { <button mat-menu-item (click)="editRules()"><mat-icon svgIcon="verified_user" /><span>Change who can join</span></button> }
          <button mat-menu-item (click)="leave()"><mat-icon svgIcon="logout" /><span>Leave {{ kind() }}</span></button>
        </mat-menu>
      </div>

      @if (notes().length) {
        <div class="notes">@for (n of notes(); track n.text) { <app-pill [tone]="n.tone" [icon]="n.icon">{{ n.text }}</app-pill> }</div>
      }
      @if (cluster()?.last_error && cluster()!.connected && !cluster()!.lobby_connected) { <div class="small error-text">{{ cluster()!.last_error }}</div> }

      <div class="stats">
        <div><b>{{ entry().inbound_peers }}</b><span>inbound peers</span></div>
        <div><b>{{ entry().outbound_peers }}</b><span>outbound peers</span></div>
        <div><b>{{ entry().network_models.length }}</b><span>models offered</span></div>
      </div>

      <div class="controls">
        <mat-slide-toggle [checked]="entry().connected" (change)="setConnected($event.checked)">Connected</mat-slide-toggle>
        <mat-slide-toggle [checked]="entry().accepting_jobs" (change)="toggleJobs()" [disabled]="!entry().connected"
          matTooltip="When off, this peer stays connected but takes no jobs from this network (maintenance).">Accept jobs</mat-slide-toggle>
        <span class="spacer"></span>
        <button mat-stroked-button (click)="request()" [disabled]="!online()"><mat-icon svgIcon="download" /> Request a model</button>
      </div>

      @if (entry().network_models.length) {
        <button class="toggle-models" (click)="open.set(!open())">
          <mat-icon [svgIcon]="open() ? 'keyboard_arrow_up' : 'keyboard_arrow_down'" /> {{ open() ? 'Hide' : 'Show' }} models
        </button>
        @if (open()) {
          <div class="filter"><mat-icon svgIcon="search" /><input type="search" placeholder="Filter models" [value]="q()" (input)="q.set($any($event.target).value)" /></div>
          <div class="models">
            @for (m of models(); track m.name) {
              <div class="model"><span class="mono ellipsis grow">{{ m.name }}</span><span class="small muted">{{ peers(m) }}</span></div>
            } @empty { <div class="small muted">No match.</div> }
          </div>
        }
      } @else if (online()) {
        <div class="small muted">No models advertised here yet.{{ kind() === 'swarm' ? ' Make sure peers have an LLM server attached and shared.' : '' }}</div>
      }
    </mat-card>
  `,
  styles: `
    .card { padding: 16px; display: flex; flex-direction: column; gap: 12px; }
    .card.focus { border-color: var(--mat-sys-primary); box-shadow: 0 0 0 1px var(--mat-sys-primary); }
    .top { display: flex; align-items: center; gap: 12px; }
    .ic { width: 40px; height: 40px; border-radius: 10px; display: grid; place-items: center; background: var(--mat-sys-surface-container-high); color: var(--app-muted); flex-shrink: 0; }
    .ic.good { color: var(--app-good); background: rgba(52,211,153,.12); } .ic.warn { color: var(--app-warn); background: rgba(251,191,36,.12); }
    .ic.info { color: var(--app-info); background: rgba(96,165,250,.12); } .ic.bad { color: var(--app-bad); background: rgba(248,113,113,.12); }
    .grow { flex: 1; }
    .name { font: var(--mat-sys-title-medium); }
    .id { background: none; border: 0; padding: 0; color: var(--app-subtle); font-size: 12px; cursor: pointer; display: inline-flex; align-items: center; gap: 4px; max-width: 100%; overflow: hidden; text-overflow: ellipsis; }
    .id mat-icon { width: 14px; height: 14px; opacity: 0; } .id:hover mat-icon { opacity: 1; }
    .notes { display: flex; gap: 6px; flex-wrap: wrap; }
    .stats { display: grid; grid-template-columns: repeat(3, 1fr); gap: 8px; }
    .stats div { background: var(--mat-sys-surface-container-low); border-radius: 10px; padding: 8px 12px; display: flex; flex-direction: column; }
    .stats b { font: var(--mat-sys-title-large); font-variant-numeric: tabular-nums; }
    .stats span { font: var(--mat-sys-body-small); color: var(--app-muted); }
    .controls { display: flex; align-items: center; gap: 16px; flex-wrap: wrap; }
    .toggle-models { align-self: flex-start; background: none; border: 0; color: var(--mat-sys-primary); cursor: pointer; display: inline-flex; align-items: center; gap: 4px; font: var(--mat-sys-label-large); padding: 0; }
    .toggle-models mat-icon { width: 18px; height: 18px; }
    .filter { display: flex; align-items: center; gap: 8px; border: 1px solid var(--app-border); border-radius: 8px; padding: 0 10px; }
    .filter mat-icon { width: 18px; height: 18px; color: var(--app-muted); }
    .filter input { flex: 1; background: none; border: 0; outline: none; color: inherit; padding: 8px 0; }
    .models { max-height: 300px; overflow-y: auto; }
    .model { display: flex; gap: 8px; align-items: center; padding: 6px 2px; border-bottom: 1px solid rgba(64, 64, 64,.5); }
    .model .mono { font-size: 13px; }
  `,
})
export class NetworkCard {
  readonly entry = input.required<ClusterStatus | SwarmStatus>();
  readonly kind = input.required<'cluster' | 'swarm'>();
  readonly focused = input(false);
  private store = inject(StatusStore);
  readonly notify = inject(Notify);
  private dialog = inject(MatDialog);
  readonly open = signal(false);
  readonly q = signal('');
  peers = peerSummary;
  creator = clusterCreator;

  readonly cluster = computed(() => (this.kind() === 'cluster' ? (this.entry() as ClusterStatus) : null));
  readonly swarm = computed(() => (this.kind() === 'swarm' ? (this.entry() as SwarmStatus) : null));
  readonly id = computed(() => this.cluster()?.cluster_id ?? this.swarm()!.swarm_id);
  readonly name = computed(() => (this.cluster() ? displayClusterName(this.cluster()!.name) : this.swarm()!.name || 'Unnamed swarm'));
  readonly online = computed(() => this.entry().connected && (this.cluster() ? this.cluster()!.lobby_connected : this.swarm()!.p2p_connected));
  readonly models = computed(() => this.entry().network_models.filter((m) => modelMatches(m, this.q())));

  readonly state = computed<{ label: string; tone: Tone; icon: string }>(() => {
    const e = this.entry();
    if (!e.connected) return { label: 'Disconnected', tone: 'neutral', icon: 'link_off' };
    if (!this.online()) return { label: 'Connecting…', tone: 'info', icon: 'sync' };
    if (e.thermal_paused) return { label: 'Paused: GPU hot', tone: 'bad', icon: 'device_thermostat' };
    if (!e.accepting_jobs) return { label: 'Maintenance', tone: 'warn', icon: 'pause_circle' };
    if (e.schedule_enabled && !e.schedule_inside_window) return { label: 'Off-hours', tone: 'warn', icon: 'schedule' };
    return { label: 'Online', tone: 'good', icon: 'check_circle' };
  });

  readonly notes = computed(() => {
    const e = this.entry();
    const required = e.required_attestation_flags ?? 0;
    const out: { text: string; tone: Tone; icon: string }[] = [
      { text: attestationRule(required), tone: required ? 'good' : 'neutral', icon: required ? 'verified_user' : 'gpp_maybe' },
    ];
    if (e.schedule_enabled) out.push({ text: `Online ${e.schedule_start || '09:00'}–${e.schedule_end || '17:00'}`, tone: 'neutral', icon: 'schedule' });
    return out;
  });

  setConnected(on: boolean) {
    const id = this.id();
    void this.notify.run(() => (this.kind() === 'cluster' ? this.store.setClusterConnected(id, on) : this.store.setSwarmConnected(id, on)), on ? 'Connecting…' : 'Disconnected');
  }

  toggleJobs() {
    const e = this.entry();
    void this.notify.run(() => (this.kind() === 'cluster' ? this.store.toggleClusterMaintenance(this.id(), e.accepting_jobs) : this.store.toggleSwarmMaintenance(this.id(), e.accepting_jobs)),
      e.accepting_jobs ? 'Jobs paused (maintenance)' : 'Accepting jobs again');
  }

  request() {
    this.dialog.open(CatalogDialog, { data: { mode: this.kind(), id: this.id(), name: this.name() }, width: '760px', maxWidth: '96vw' });
  }

  editRules() {
    const c = this.cluster()!;
    this.dialog.open(ClusterRulesDialog, { data: { id: c.cluster_id, name: this.name(), flags: c.required_attestation_flags ?? 0 }, width: '520px', maxWidth: '96vw' });
  }

  async leave() {
    const ok = await this.notify.confirm({ title: `Leave ${this.name()}?`, message: `You stop sharing and using models in this ${this.kind()}. You can join again later${this.kind() === 'swarm' ? ' with its token' : ''}.`, confirm: 'Leave', danger: true });
    if (!ok) return;
    void this.notify.run(() => (this.kind() === 'cluster' ? this.store.leaveCluster(this.id()) : this.store.leaveSwarm(this.id())), 'Left ' + this.name());
  }
}
