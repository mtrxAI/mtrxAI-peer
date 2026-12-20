import { Component, computed, inject, input } from '@angular/core';
import { MatProgressBarModule } from '@angular/material/progress-bar';
import { MatIconModule } from '@angular/material/icon';
import { StatusStore } from '../core/status.store';
import { humanize, jobStatusTone, formatRelative } from '../core/format';
import { Pill } from './pill';

interface Job { id: string; model: string; status: string; progress?: number; message?: string; where: string; updated: number; peers?: string[]; }

/** Model pulls / warm-ups on this machine and model start requests sent to clusters and swarms. */
@Component({
  selector: 'app-jobs-list',
  imports: [MatProgressBarModule, MatIconModule, Pill],
  template: `
    @for (j of jobs(); track j.id) {
      <div class="job">
        <div class="row">
          <span class="m ellipsis">{{ j.model }}</span>
          <span class="spacer"></span>
          <app-pill [tone]="tone(j.status)">{{ human(j.status) }}</app-pill>
        </div>
        <div class="small muted">{{ j.where }} · {{ rel(j.updated) }}@if (j.message) { · {{ j.message }} }</div>
        @if (j.peers?.length) { <div class="small subtle">Already on {{ j.peers!.length }} peer(s)</div> }
        @if (j.status === 'downloading' && j.progress != null) {
          <mat-progress-bar mode="determinate" [value]="j.progress" [attr.aria-label]="'Download ' + j.progress + '%'" />
        } @else if (j.status === 'warming' || j.status === 'downloading') {
          <mat-progress-bar mode="indeterminate" />
        }
      </div>
    } @empty {
      <div class="none">{{ emptyText() }}</div>
    }
  `,
  styles: `
    .job { padding: 10px 16px; border-bottom: 1px solid var(--app-border); display: flex; flex-direction: column; gap: 4px; }
    .job:last-child { border-bottom: 0; }
    .m { font: var(--mat-sys-title-small); font-family: var(--mono); font-size: 13px; }
    .none { padding: 16px; color: var(--app-muted); font: var(--mat-sys-body-small); }
  `,
})
export class JobsList {
  private store = inject(StatusStore);
  readonly kind = input<'all' | 'local' | 'network'>('all');
  readonly emptyText = input('No jobs right now.');
  tone = jobStatusTone;
  human = humanize;
  rel = formatRelative;

  readonly jobs = computed<Job[]>(() => {
    const s = this.store.status();
    if (!s) return [];
    const out: Job[] = [];
    if (this.kind() !== 'network') {
      for (const r of s.local_model_runs ?? []) out.push({ id: 'l' + r.job_id, model: r.model, status: r.status, progress: r.progress_pct, message: r.message, where: 'This machine', updated: r.updated_at_unix });
    }
    if (this.kind() !== 'local') {
      for (const r of s.model_start_requests ?? []) {
        const where = r.cluster_id ? 'Cluster ' + this.store.clusterLabel(r.cluster_id) : r.swarm_id ? 'Swarm ' + this.store.swarmLabel(r.swarm_id) : 'Network';
        out.push({ id: 'r' + r.req_id, model: r.model, status: r.status, progress: r.progress_pct, message: r.message, where, updated: r.updated_at_unix, peers: r.peers });
      }
    }
    return out.sort((a, b) => b.updated - a.updated);
  });
}
