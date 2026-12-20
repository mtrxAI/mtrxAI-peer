import { Component, OnDestroy, computed, inject, signal } from '@angular/core';
import { RouterLink } from '@angular/router';
import { MatCardModule } from '@angular/material/card';
import { MatButtonModule } from '@angular/material/button';
import { MatIconModule } from '@angular/material/icon';
import { MatButtonToggleModule } from '@angular/material/button-toggle';
import { MatProgressBarModule } from '@angular/material/progress-bar';
import { StatusStore } from '../../core/status.store';
import { GpuSample } from '../../core/types';
import { formatMb, formatTime, gpuRuntimeLabel } from '../../core/format';
import { PageHeader } from '../../shared/page-header';
import { Pill } from '../../shared/pill';
import { StatTile } from '../../shared/stat-tile';
import { EmptyState } from '../../shared/empty-state';
import { ChartView, ChartSeries, SERIES } from '../../shared/chart';

interface Metric { id: string; title: string; unit: string; yMax?: number; color: string; pick: (s: GpuSample) => number | null | undefined; }

// One chart per measure: GPU load, memory, temperature and power have different scales,
// so they are drawn as small multiples instead of one chart with several y-axes.
const METRICS: Metric[] = [
  { id: 'util', title: 'GPU load', unit: '%', yMax: 100, color: SERIES[0], pick: (s) => s.utilization_pct },
  { id: 'vram', title: 'Memory used', unit: ' GB', color: SERIES[2], pick: (s) => (s.memory_used_mb != null ? +(s.memory_used_mb / 1024).toFixed(2) : null) },
  { id: 'temp', title: 'Temperature', unit: ' °C', color: SERIES[1], pick: (s) => s.temperature_c },
  { id: 'power', title: 'Power draw', unit: ' W', color: SERIES[3], pick: (s) => s.power_draw_w },
];

@Component({
  selector: 'app-hardware',
  imports: [RouterLink, MatCardModule, MatButtonModule, MatIconModule, MatButtonToggleModule, MatProgressBarModule, PageHeader, Pill, StatTile, EmptyState, ChartView],
  template: `
    <div class="page">
      <app-page-header heading="Hardware" icon="memory" description="GPU of this peer, recent load and the thermal guard that pauses jobs when it runs hot.">
        <a mat-stroked-button routerLink="/settings" [queryParams]="{ tab: 'hardware' }"><mat-icon svgIcon="tune" /> Thermal guard</a>
      </app-page-header>

      @if (guard()?.active) {
        <div class="banner bad">
          <mat-icon svgIcon="device_thermostat" />
          <span>The thermal guard paused new jobs: the GPU reached {{ guard()!.peak_temp_c ?? '?' }} °C (limit {{ guard()!.threshold_c }} °C).
            {{ s()?.gpu_thermal_auto_resume === false ? 'Resume from the network menu once it has cooled down.' : 'Jobs resume automatically once it cools down.' }}</span>
        </div>
      }

      @if (!gpu()?.available) {
        <app-empty icon="memory" heading="No GPU detected"
          text="This peer could not read a GPU (NVIDIA, AMD or Apple). Models still run on the CPU through your LLM servers." />
      } @else {
        <div class="grid tiles">
          <app-stat label="GPU" icon="memory" [value]="gpu()!.name || 'GPU'" [sub]="(gpu()!.producer || '') + (gpu()!.architecture ? ' · ' + gpu()!.architecture : '')" />
          <app-stat label="Load" icon="speed" [value]="(gpu()!.utilization_pct ?? 0) + '%'" [sub]="'memory bus ' + (gpu()!.memory_utilization_pct ?? 0) + '%'" />
          <app-stat label="Memory" icon="sd_card" [value]="mb(gpu()!.memory_used_mb) + ' / ' + mb(gpu()!.memory_total_mb)" [sub]="mb(gpu()!.memory_free_mb) + ' free'" />
          <app-stat label="Temperature" icon="device_thermostat" [value]="gpu()!.temperature_c != null ? gpu()!.temperature_c + ' °C' : '—'"
            [tone]="tempTone()" [sub]="'pause at ' + (s()?.gpu_thermal_threshold_c ?? guard()?.threshold_c ?? 85) + ' °C'" />
          @if (gpu()!.power_draw_w != null) { <app-stat label="Power" icon="bolt" [value]="gpu()!.power_draw_w + ' W'" /> }
          <app-stat label="Runtime" icon="terminal" [value]="runtime()" [sub]="gpu()!.driver_version ? 'driver ' + gpu()!.driver_version : ''" />
        </div>

        <mat-card appearance="outlined" class="panel">
          <div class="panel-head">
            <h3>History</h3><span class="spacer"></span>
            <mat-button-toggle-group hideSingleSelectionIndicator [value]="range()" (change)="range.set($event.value)" aria-label="History range">
              <mat-button-toggle value="short">10 min</mat-button-toggle>
              <mat-button-toggle value="long">1 hour</mat-button-toggle>
            </mat-button-toggle-group>
          </div>
          <div class="panel-body">
            @if (samples().length < 2) {
              <div class="muted small">Collecting samples… the first points appear within a minute.</div>
            } @else {
              <div class="grid cols-2">
                @for (c of charts(); track c.id) {
                  <div class="metric">
                    <div class="row between"><span class="label">{{ c.title }}</span><span class="small">{{ c.last }}</span></div>
                    <app-chart type="line" [labels]="labels()" [series]="c.series" [height]="150" [yMax]="c.yMax" [unit]="c.unit" [ariaLabel]="c.title + ' over time'" />
                  </div>
                }
              </div>
              <div class="small subtle">{{ range() === 'short' ? 'Sampled every 10 seconds.' : 'Sampled every minute.' }} Hover a chart to read the values.</div>
            }
          </div>
        </mat-card>

        @if ((gpu()!.devices?.length ?? 0) > 1) {
          <mat-card appearance="outlined" class="panel">
            <div class="panel-head"><h3>Devices</h3><span class="small muted">{{ gpu()!.devices!.length }} GPUs</span></div>
            <div class="panel-body flush">
              @for (d of gpu()!.devices!; track d.index) {
                <div class="dev">
                  <span class="idx">#{{ d.index }}</span>
                  <span class="grow ellipsis">{{ d.name }}</span>
                  <div class="bar"><div class="row between small"><span class="muted">Load</span><span>{{ d.utilization_pct ?? 0 }}%</span></div>
                    <mat-progress-bar mode="determinate" [value]="d.utilization_pct ?? 0" [attr.aria-label]="'GPU ' + d.index + ' load'" /></div>
                  <div class="bar"><div class="row between small"><span class="muted">Memory</span><span>{{ mb(d.memory_used_mb) }} / {{ mb(d.memory_total_mb) }}</span></div>
                    <mat-progress-bar mode="determinate" [value]="d.memory_total_mb ? (100 * d.memory_used_mb) / d.memory_total_mb : 0" [attr.aria-label]="'GPU ' + d.index + ' memory'" /></div>
                  <span class="temp small">{{ d.temperature_c != null ? d.temperature_c + ' °C' : '—' }}</span>
                </div>
              }
            </div>
          </mat-card>
        }

        <mat-card appearance="outlined" class="panel">
          <div class="panel-head"><h3>Thermal guard</h3><span class="spacer"></span>
            <app-pill [tone]="s()?.gpu_thermal_guard_enabled === false ? 'neutral' : 'good'" [icon]="s()?.gpu_thermal_guard_enabled === false ? 'block' : 'check_circle'">
              {{ s()?.gpu_thermal_guard_enabled === false ? 'Off' : 'On' }}</app-pill>
          </div>
          <div class="panel-body">
            <dl class="kv">
              <dt>Pause new jobs at</dt><dd>{{ s()?.gpu_thermal_threshold_c ?? 85 }} °C for {{ s()?.gpu_thermal_duration_secs ?? 60 }} s</dd>
              <dt>Resume below</dt><dd>{{ s()?.gpu_thermal_cooldown_c ?? 75 }} °C ({{ s()?.gpu_thermal_auto_resume === false ? 'manual resume' : 'automatic' }})</dd>
              @if (guard()?.triggered_at) { <dt>Last triggered</dt><dd>{{ time(guard()!.triggered_at!) }}, peak {{ guard()!.peak_temp_c }} °C</dd> }
            </dl>
          </div>
        </mat-card>
      }
    </div>
  `,
  styles: `
    .banner { display: flex; gap: 10px; align-items: center; padding: 10px 14px; border-radius: 10px; border: 1px solid; }
    .banner.bad { color: var(--app-bad); border-color: rgba(248, 113, 113, .35); background: rgba(248, 113, 113, .08); }
    .banner span { color: var(--mat-sys-on-surface); }
    .metric { display: flex; flex-direction: column; gap: 6px; min-width: 0; }
    .dev { display: grid; grid-template-columns: 40px minmax(120px, 1fr) 180px 180px 60px; gap: 16px; align-items: center; padding: 10px 16px; border-bottom: 1px solid var(--app-border); }
    .dev:last-child { border-bottom: 0; }
    .idx { color: var(--app-muted); font-family: var(--mono); }
    .temp { text-align: right; }
    @media (max-width: 760px) { .dev { grid-template-columns: 32px 1fr; } .dev .bar, .dev .temp { grid-column: 2; text-align: left; } }
  `,
})
export class HardwarePage implements OnDestroy {
  readonly store = inject(StatusStore);
  private release = this.store.useLive();
  readonly range = signal<'short' | 'long'>('short');
  readonly s = this.store.status;
  readonly gpu = computed(() => this.s()?.gpu_host ?? null);
  readonly guard = computed(() => this.s()?.gpu_thermal_guard ?? null);
  readonly samples = computed(() => {
    const h = this.s()?.gpu_history;
    return (this.range() === 'short' ? h?.short : h?.long) ?? [];
  });
  readonly labels = computed(() => this.samples().map((x) => formatTime(x.ts_unix, this.range() === 'short')));
  readonly charts = computed(() => {
    const samples = this.samples();
    return METRICS.flatMap((m) => {
      const data = samples.map((x) => { const v = m.pick(x); return v == null ? null : v; });
      if (!data.some((v) => v != null)) return [];
      const last = [...data].reverse().find((v) => v != null);
      let yMax = m.yMax;
      if (m.id === 'vram' && this.gpu()?.memory_total_mb) yMax = +(this.gpu()!.memory_total_mb! / 1024).toFixed(1);
      const series: ChartSeries[] = [{ label: m.title, data, color: m.color, fill: true }];
      return [{ id: m.id, title: m.title, unit: m.unit, yMax, series, last: last != null ? `${last}${m.unit}` : '' }];
    });
  });
  readonly tempTone = computed<'' | 'good' | 'warn' | 'bad'>(() => {
    const t = this.gpu()?.temperature_c;
    const limit = this.s()?.gpu_thermal_threshold_c ?? this.guard()?.threshold_c ?? 85;
    if (t == null) return '';
    if (t >= limit) return 'bad';
    if (t >= limit - 10) return 'warn';
    return '';
  });
  readonly runtime = computed(() => gpuRuntimeLabel(this.gpu()));
  mb = formatMb;
  time = (u: number) => formatTime(u);

  ngOnDestroy() { this.release(); }
}
