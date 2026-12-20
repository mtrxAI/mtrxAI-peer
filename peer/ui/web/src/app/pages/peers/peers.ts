import { Component, OnDestroy, OnInit, computed, inject, input, signal } from '@angular/core';
import { MatDialog } from '@angular/material/dialog';
import { MatCardModule } from '@angular/material/card';
import { MatButtonModule } from '@angular/material/button';
import { MatIconModule } from '@angular/material/icon';
import { MatTableModule } from '@angular/material/table';
import { MatSortModule, Sort } from '@angular/material/sort';
import { MatButtonToggleModule } from '@angular/material/button-toggle';
import { MatTooltipModule } from '@angular/material/tooltip';
import { MatMenuModule } from '@angular/material/menu';
import { StatusStore } from '../../core/status.store';
import { Notify } from '../../core/notify';
import { PeerConnection } from '../../core/types';
import { PEER_WARNINGS, attestationLabel, formatBytes, formatDateTime, formatDuration, formatRate, formatTokens } from '../../core/format';
import { PageHeader } from '../../shared/page-header';
import { Pill } from '../../shared/pill';
import { StatTile } from '../../shared/stat-tile';
import { EmptyState } from '../../shared/empty-state';
import { ReportPeerDialog } from '../../dialogs/report-peer-dialog';

@Component({
  selector: 'app-peers',
  imports: [MatCardModule, MatButtonModule, MatIconModule, MatTableModule, MatSortModule, MatButtonToggleModule, MatTooltipModule, MatMenuModule, PageHeader, Pill, StatTile, EmptyState],
  templateUrl: './peers.html',
  styleUrl: './peers.scss',
})
export class PeersPage implements OnInit, OnDestroy {
  readonly store = inject(StatusStore);
  private notify = inject(Notify);
  private dialog = inject(MatDialog);
  readonly q = input<string>();
  readonly search = signal('');
  readonly dir = signal<'all' | 'inbound' | 'outbound'>('all');
  readonly sort = signal<Sort>({ active: 'tps', direction: 'desc' });
  private release = this.store.useLive();
  readonly cols = ['peer', 'net', 'since', 'tps', 'rpm', 'active', 'tokens', 'traffic', 'latency', 'flags', 'actions'];
  rate = formatRate;
  tok = formatTokens;
  bytes = formatBytes;
  dur = formatDuration;
  when = formatDateTime;
  att = attestationLabel;
  warn = (w: string) => PEER_WARNINGS[w] || w;
  attested = (p: PeerConnection) => (p.attestation_flags & 1) !== 0;

  readonly rows = computed(() => {
    const q = this.search().trim().toLowerCase();
    const d = this.dir();
    const s = this.sort();
    const val = (p: PeerConnection): number | string => {
      const st = p.stats;
      switch (s.active) {
        case 'since': return p.since_secs;
        case 'tps': return st?.tokens_per_sec ?? 0;
        case 'rpm': return st?.requests_per_min ?? 0;
        case 'active': return st?.active_requests ?? 0;
        case 'tokens': return st?.lifetime_tokens ?? 0;
        case 'traffic': return (st?.bytes_received ?? 0) + (st?.bytes_sent ?? 0);
        case 'latency': return st?.avg_duration_ms ?? 0;
        default: return p.peer_id;
      }
    };
    const list = this.store.peers()
      .filter((p) => d === 'all' || p.direction === d)
      .filter((p) => !q || [p.peer_id, p.cluster_id, p.swarm_id, p.stats?.last_model, this.netLabel(p)].filter(Boolean).join(' ').toLowerCase().includes(q));
    if (s.direction) {
      const k = s.direction === 'asc' ? 1 : -1;
      list.sort((a, b) => { const x = val(a), y = val(b); return (x < y ? -1 : x > y ? 1 : 0) * k; });
    }
    return list;
  });
  readonly totals = computed(() => {
    const peers = this.store.peers();
    return {
      inbound: peers.filter((p) => p.direction === 'inbound').length,
      outbound: peers.filter((p) => p.direction === 'outbound').length,
      attested: peers.filter((p) => (p.attestation_flags & 1) !== 0).length,
      errors: peers.reduce((a, p) => a + (p.stats?.error_count ?? 0), 0),
    };
  });

  ngOnInit() {
    this.search.set(this.q() || '');
    void this.store.loadBlockedPeers();
  }
  ngOnDestroy() { this.release(); }

  netLabel(p: PeerConnection) {
    if (p.cluster_id) return 'Cluster ' + this.store.clusterLabel(p.cluster_id);
    if (p.swarm_id) return 'Swarm ' + this.store.swarmLabel(p.swarm_id);
    return '—';
  }

  async block(p: PeerConnection) {
    if (!(await this.notify.confirm({ title: 'Block this peer?', message: 'Connections from and to ' + p.peer_id.slice(0, 8) + '… are refused on this peer. You can unblock it later.', confirm: 'Block', danger: true }))) return;
    void this.notify.run(() => this.store.blockPeer(p.peer_id), 'Peer blocked');
  }
  report(p: PeerConnection) {
    this.dialog.open(ReportPeerDialog, { data: p.peer_id, width: '480px' }).afterClosed().subscribe((ok) => { if (ok) this.notify.ok('Peer reported and blocked'); });
  }
  unblock(id: string) { void this.notify.run(() => this.store.unblockPeer(id), 'Peer unblocked'); }
  copy(id: string) { void this.notify.copy(id, 'Peer ID copied'); }
}
