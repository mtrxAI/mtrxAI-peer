import { Component, OnDestroy, computed, inject } from '@angular/core';
import { RouterLink } from '@angular/router';
import { MatCardModule } from '@angular/material/card';
import { MatButtonModule } from '@angular/material/button';
import { MatIconModule } from '@angular/material/icon';
import { MatProgressBarModule } from '@angular/material/progress-bar';
import { StatusStore } from '../../core/status.store';
import { PageHeader } from '../../shared/page-header';
import { StatTile } from '../../shared/stat-tile';
import { OffersPanel } from '../../shared/offers-panel';
import { JobsList } from '../../shared/jobs-list';
import { Sparkline } from '../../shared/sparkline';
import { Pill } from '../../shared/pill';
import { formatMb, formatRate, formatTokens, displayClusterName } from '../../core/format';

@Component({
  selector: 'app-overview',
  imports: [RouterLink, MatCardModule, MatButtonModule, MatIconModule, MatProgressBarModule, PageHeader, StatTile, OffersPanel, JobsList, Sparkline, Pill],
  templateUrl: './overview.html',
  styleUrl: './overview.scss',
})
export class OverviewPage implements OnDestroy {
  readonly store = inject(StatusStore);
  private release = this.store.useLive();
  readonly s = this.store.status;
  rate = formatRate;
  tok = formatTokens;
  mb = formatMb;
  cname = displayClusterName;

  readonly liveSeries = computed(() => this.store.live().map((x) => x.tokensPerSec));
  readonly gpu = computed(() => this.s()?.gpu_host ?? null);
  readonly vramPct = computed(() => {
    const g = this.gpu();
    return g?.memory_total_mb ? Math.round(((g.memory_used_mb ?? 0) / g.memory_total_mb) * 100) : 0;
  });
  readonly sessionTokens = computed(() => this.store.peers().reduce((a, p) => a + (p.stats?.session_tokens ?? 0), 0));
  readonly hasJobs = computed(() => (this.s()?.local_model_runs?.length ?? 0) + (this.s()?.model_start_requests?.length ?? 0) > 0);

  /** First-run guidance: what is missing for this peer to be useful. */
  readonly todo = computed(() => {
    const s = this.s();
    if (!s) return [];
    const out: { icon: string; text: string; link: string; action: string }[] = [];
    if (!this.store.mobile && !(s.llm_servers?.length)) out.push({ icon: 'dns', text: 'Attach a local LLM server to share models and earn credits.', link: '/servers', action: 'Add server' });
    if (!s.clusters?.length && !s.swarms?.length) out.push({ icon: 'hub', text: 'Join a cluster or swarm to reach models on other peers.', link: '/clusters', action: 'Join a cluster' });
    return out;
  });

  ngOnDestroy() { this.release(); }
}
