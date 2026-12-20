import { Component, OnDestroy, OnInit, computed, inject, signal } from '@angular/core';
import { Router, RouterLink } from '@angular/router';
import { FormsModule } from '@angular/forms';
import { MatCardModule } from '@angular/material/card';
import { MatButtonModule } from '@angular/material/button';
import { MatIconModule } from '@angular/material/icon';
import { MatButtonToggleModule } from '@angular/material/button-toggle';
import { MatTableModule } from '@angular/material/table';
import { MatSortModule, Sort } from '@angular/material/sort';
import { MatPaginatorModule, PageEvent } from '@angular/material/paginator';
import { MatFormFieldModule } from '@angular/material/form-field';
import { MatInputModule } from '@angular/material/input';
import { MatSelectModule } from '@angular/material/select';
import { MatProgressBarModule } from '@angular/material/progress-bar';
import { MatTooltipModule } from '@angular/material/tooltip';
import { StatusStore } from '../../core/status.store';
import { errMsg, get } from '../../core/api';
import { Transaction, TransactionStats } from '../../core/types';
import { Tone, formatDateTime, formatRate, formatSigned, formatTokens, humanize, jobStatusTone, shortId } from '../../core/format';
import { PageHeader } from '../../shared/page-header';
import { Pill } from '../../shared/pill';
import { StatTile } from '../../shared/stat-tile';
import { EmptyState } from '../../shared/empty-state';
import { ChartView, ChartSeries, SERIES } from '../../shared/chart';
import { Sparkline } from '../../shared/sparkline';

type RangeId = '1h' | '1d' | '1w' | '1m' | '1y' | 'all';
type Measure = 'credits' | 'tokens';

const RANGES: { id: RangeId; label: string; secs: number | null; bucket: number }[] = [
  { id: '1h', label: '1 hour', secs: 3600, bucket: 300 },
  { id: '1d', label: '1 day', secs: 86400, bucket: 3600 },
  { id: '1w', label: '1 week', secs: 7 * 86400, bucket: 12 * 3600 },
  { id: '1m', label: '30 days', secs: 30 * 86400, bucket: 86400 },
  { id: '1y', label: '1 year', secs: 365 * 86400, bucket: 30 * 86400 },
  { id: 'all', label: 'All', secs: null, bucket: 0 },
];

/** The peer serves at most 500 rows per call; analytics reads up to this many rows in the range. */
const PAGE = 500;
const MAX_ROWS = 2000;

/** Token flows, in fixed series order so a flow keeps its color whatever the filter. */
const FLOWS = [
  { id: 'served', label: 'Served to peers', color: SERIES[0] },
  { id: 'used', label: 'Used from cluster peers', color: SERIES[1] },
  { id: 'swarm', label: 'Swarm', color: SERIES[2] },
  { id: 'local', label: 'Local', color: SERIES[3] },
] as const;
type FlowId = (typeof FLOWS)[number]['id'];

export function txTime(t: Transaction): number {
  return t.settled_at_unix > 0 ? t.settled_at_unix : t.reported_at_unix;
}

export function txFlow(t: Transaction): FlowId {
  if (t.status === 'local' || t.role === 'local') return 'local';
  if (t.status === 'swarm') return 'swarm';
  return t.role === 'provider' ? 'served' : 'used';
}

interface Bar { key: string; label: string; a: number; b: number; }

@Component({
  selector: 'app-analytics',
  imports: [RouterLink, FormsModule, MatCardModule, MatButtonModule, MatIconModule, MatButtonToggleModule, MatTableModule, MatSortModule,
    MatPaginatorModule, MatFormFieldModule, MatInputModule, MatSelectModule, MatProgressBarModule, MatTooltipModule,
    PageHeader, Pill, StatTile, EmptyState, ChartView, Sparkline],
  templateUrl: './analytics.html',
  styleUrl: './analytics.scss',
})
export class AnalyticsPage implements OnInit, OnDestroy {
  readonly store = inject(StatusStore);
  private router = inject(Router);
  private release = this.store.useLive();
  readonly ranges = RANGES;
  readonly flows = FLOWS;
  readonly range = signal<RangeId>((localStorage.getItem('mtrxai_analytics_range') as RangeId) || '1w');
  readonly measure = signal<Measure>('credits');
  readonly loading = signal(false);
  readonly error = signal('');
  readonly txs = signal<Transaction[]>([]);
  readonly truncated = signal(false);
  readonly stats = signal<TransactionStats | null>(null);
  readonly loadedAt = signal(0);

  // table state
  readonly search = signal('');
  readonly flowFilter = signal<'' | FlowId>('');
  readonly statusFilter = signal('');
  readonly sort = signal<Sort>({ active: 'time', direction: 'desc' });
  readonly pageIndex = signal(0);
  readonly pageSize = signal(25);
  readonly cols = ['time', 'flow', 'model', 'peer', 'tokens', 'credits', 'status'];

  tok = formatTokens;
  signed = formatSigned;
  when = formatDateTime;
  short = shortId;
  human = humanize;
  rate = formatRate;
  tone = (s: string): Tone => jobStatusTone(s);
  flowLabel = (id: string) => FLOWS.find((f) => f.id === id)?.label ?? id;
  flowColor = (id: string) => FLOWS.find((f) => f.id === id)?.color ?? SERIES[7];
  flowOf = txFlow;
  timeOf = txTime;

  private since(): number | null {
    const r = RANGES.find((x) => x.id === this.range())!;
    return r.secs ? Math.floor(Date.now() / 1000) - r.secs : null;
  }

  ngOnInit() { void this.load(); }
  ngOnDestroy() { this.release(); }

  setRange(r: RangeId) {
    this.range.set(r);
    localStorage.setItem('mtrxai_analytics_range', r);
    this.pageIndex.set(0);
    void this.load();
  }

  async load() {
    this.loading.set(true);
    this.error.set('');
    const since = this.since();
    try {
      const statsP = get<TransactionStats>('/api/client/transactions/stats' + (since ? '?since_unix=' + since : ''));
      // The list endpoint has no time filter (newest first), so page until we are past the range start.
      const rows: Transaction[] = [];
      let truncated = false;
      for (let offset = 0; ; offset += PAGE) {
        const batch = await get<Transaction[]>(`/api/client/transactions?limit=${PAGE}&offset=${offset}`);
        rows.push(...batch);
        const oldest = batch.length ? txTime(batch[batch.length - 1]) : 0;
        if (batch.length < PAGE || (since && oldest < since)) break;
        if (rows.length >= MAX_ROWS) { truncated = true; break; }
      }
      this.txs.set(since ? rows.filter((t) => txTime(t) >= since) : rows);
      this.truncated.set(truncated);
      this.stats.set(await statsP);
      this.loadedAt.set(Date.now());
    } catch (e) {
      this.error.set(errMsg(e));
    } finally {
      this.loading.set(false);
    }
  }

  // ---- KPIs ----
  readonly kpi = computed(() => {
    const st = this.stats();
    const earned = (st?.by_model ?? []).reduce((a, m) => a + m.earned, 0);
    const spent = (st?.by_model ?? []).reduce((a, m) => a + m.consumed, 0);
    const tokens: Record<FlowId, number> = { served: 0, used: 0, swarm: 0, local: 0 };
    const requests: Record<FlowId, number> = { served: 0, used: 0, swarm: 0, local: 0 };
    let failed = 0, pending = 0;
    const peers = new Set<string>();
    for (const t of this.txs()) {
      const f = txFlow(t);
      tokens[f] += t.total_tokens || 0;
      requests[f]++;
      if (t.status === 'rejected' || t.status === 'mismatched' || t.status === 'failed') failed++;
      if (t.status === 'pending') pending++;
      if (t.counterparty_peer_id && f !== 'local') peers.add(t.counterparty_peer_id);
    }
    // Swarm and local totals from the stats endpoint cover the whole range even when the list was capped.
    if (st && this.truncated()) { tokens.local = st.local_tokens; tokens.swarm = st.swarm_tokens; }
    const total = this.txs().length;
    return { earned, spent, net: earned - spent, tokens, requests, failed, pending, total, peers: peers.size };
  });

  // ---- time series ----
  private buckets = computed(() => {
    const txs = this.txs();
    const r = RANGES.find((x) => x.id === this.range())!;
    const now = Math.floor(Date.now() / 1000);
    let start = r.secs ? now - r.secs : txs.length ? Math.min(...txs.map(txTime)) : now - 86400;
    let size = r.bucket;
    if (!size) {
      const span = Math.max(3600, now - start);
      size = span <= 2 * 86400 ? 3600 : span <= 60 * 86400 ? 86400 : span <= 365 * 86400 ? 7 * 86400 : 30 * 86400;
    }
    start = Math.floor(start / size) * size;
    const n = Math.max(1, Math.ceil((now - start + 1) / size));
    const fmt = (u: number) => {
      const d = new Date(u * 1000);
      if (size < 43200) return d.toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' });
      if (size % 86400) return d.toLocaleString([], { month: 'short', day: 'numeric', hour: '2-digit' });
      if (size < 30 * 86400) return d.toLocaleDateString([], { month: 'short', day: 'numeric' });
      return d.toLocaleDateString([], { month: 'short', year: '2-digit' });
    };
    const labels = Array.from({ length: n }, (_, i) => fmt(start + i * size));
    const tokens: Record<FlowId, number[]> = { served: [], used: [], swarm: [], local: [] };
    for (const f of FLOWS) tokens[f.id] = new Array(n).fill(0);
    const earned = new Array(n).fill(0);
    const spent = new Array(n).fill(0);
    for (const t of txs) {
      const i = Math.min(n - 1, Math.max(0, Math.floor((txTime(t) - start) / size)));
      tokens[txFlow(t)][i] += t.total_tokens || 0;
      if (t.status === 'settled') {
        if (t.local_credit_delta > 0) earned[i] += t.local_credit_delta;
        else spent[i] += -t.local_credit_delta;
      }
    }
    return { labels, tokens, earned, spent };
  });

  readonly tokenLabels = computed(() => this.buckets().labels);
  readonly tokenSeries = computed<ChartSeries[]>(() => {
    const b = this.buckets();
    // Only flows that appear in the range get a series; colors stay fixed per flow.
    return FLOWS.filter((f) => b.tokens[f.id].some((v) => v > 0))
      .map((f) => ({ label: f.label, data: b.tokens[f.id], color: f.color, stack: 'tokens' }));
  });
  readonly creditSeries = computed<ChartSeries[]>(() => {
    const b = this.buckets();
    return [
      { label: 'Earned', data: b.earned, color: SERIES[2] },
      { label: 'Spent', data: b.spent, color: SERIES[1] },
    ];
  });
  readonly hasCredits = computed(() => this.buckets().earned.some((v) => v > 0) || this.buckets().spent.some((v) => v > 0));

  // ---- breakdowns ----
  private top(kind: 'model' | 'peer'): Bar[] {
    if (this.measure() === 'credits') {
      const st = this.stats();
      const list = kind === 'model'
        ? (st?.by_model ?? []).map((m) => ({ key: m.model, label: m.model, a: m.earned, b: m.consumed }))
        : (st?.by_peer ?? []).map((p) => ({ key: p.peer_id, label: shortId(p.peer_id, 10), a: p.earned, b: p.consumed }));
      return list.slice(0, 8);
    }
    const map = new Map<string, Bar>();
    for (const t of this.txs()) {
      const f = txFlow(t);
      if (kind === 'peer' && (f === 'local' || !t.counterparty_peer_id)) continue;
      const key = kind === 'model' ? t.model : t.counterparty_peer_id;
      const bar = map.get(key) ?? { key, label: kind === 'model' ? key : shortId(key, 10), a: 0, b: 0 };
      if (f === 'served') bar.a += t.total_tokens || 0; else bar.b += t.total_tokens || 0;
      map.set(key, bar);
    }
    return [...map.values()].sort((x, y) => y.a + y.b - (x.a + x.b)).slice(0, 8);
  }
  readonly topModels = computed(() => this.top('model'));
  readonly topPeers = computed(() => this.top('peer'));
  barSeries(bars: Bar[]): ChartSeries[] {
    const credits = this.measure() === 'credits';
    return [
      { label: credits ? 'Earned' : 'Served', data: bars.map((b) => b.a), color: credits ? SERIES[2] : SERIES[0] },
      { label: credits ? 'Spent' : 'Used', data: bars.map((b) => b.b), color: SERIES[1] },
    ];
  }
  barLabels(bars: Bar[]) { return bars.map((b) => (b.label.length > 28 ? b.label.slice(0, 27) + '…' : b.label)); }

  readonly outcomes = computed(() => {
    const counts = new Map<string, number>();
    for (const t of this.txs()) counts.set(t.status, (counts.get(t.status) ?? 0) + 1);
    const total = this.txs().length || 1;
    return [...counts.entries()].sort((a, b) => b[1] - a[1]).map(([status, n]) => ({ status, n, pct: (100 * n) / total }));
  });

  readonly liveSeries = computed(() => this.store.live().map((s) => s.tokensPerSec));
  readonly liveNow = computed(() => this.store.trafficNow());

  // ---- table ----
  readonly statuses = computed(() => [...new Set(this.txs().map((t) => t.status))].sort());
  readonly filtered = computed(() => {
    const q = this.search().trim().toLowerCase();
    const flow = this.flowFilter();
    const status = this.statusFilter();
    const s = this.sort();
    const rows = this.txs().filter((t) =>
      (!flow || txFlow(t) === flow) && (!status || t.status === status) &&
      (!q || [t.model, t.counterparty_peer_id, t.req_id].join(' ').toLowerCase().includes(q)));
    if (s.direction) {
      const k = s.direction === 'asc' ? 1 : -1;
      const val = (t: Transaction): number | string => {
        switch (s.active) {
          case 'tokens': return t.total_tokens;
          case 'credits': return t.local_credit_delta;
          case 'model': return t.model;
          case 'peer': return t.counterparty_peer_id;
          case 'status': return t.status;
          case 'flow': return txFlow(t);
          default: return txTime(t);
        }
      };
      rows.sort((a, b) => { const x = val(a), y = val(b); return (x < y ? -1 : x > y ? 1 : 0) * k; });
    }
    return rows;
  });
  readonly pageRows = computed(() => {
    const start = this.pageIndex() * this.pageSize();
    return this.filtered().slice(start, start + this.pageSize());
  });
  onPage(e: PageEvent) { this.pageIndex.set(e.pageIndex); this.pageSize.set(e.pageSize); }
  resetPage() { this.pageIndex.set(0); }

  openPeer(id: string) {
    if (id) void this.router.navigate(['/peers'], { queryParams: { q: id } });
  }

  exportCsv() {
    const head = ['time', 'flow', 'role', 'model', 'counterparty_peer_id', 'total_tokens', 'local_credit_delta', 'status', 'req_id'];
    const esc = (v: unknown) => { const s = String(v ?? ''); return /[",\n]/.test(s) ? '"' + s.replace(/"/g, '""') + '"' : s; };
    const lines = [head.join(',')].concat(this.filtered().map((t) => [
      new Date(txTime(t) * 1000).toISOString(), txFlow(t), t.role, t.model, t.counterparty_peer_id, t.total_tokens, t.local_credit_delta, t.status, t.req_id,
    ].map(esc).join(',')));
    const blob = new Blob([lines.join('\n')], { type: 'text/csv' });
    const a = document.createElement('a');
    a.href = URL.createObjectURL(blob);
    a.download = `mtrxai-transactions-${this.range()}.csv`;
    a.click();
    setTimeout(() => URL.revokeObjectURL(a.href), 1000);
  }
}
