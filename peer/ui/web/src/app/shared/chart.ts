import { AfterViewInit, Component, ElementRef, OnDestroy, effect, input, viewChild } from '@angular/core';
import {
  BarController, BarElement, CategoryScale, Chart, ChartConfiguration, DoughnutController, ArcElement, Filler, Legend,
  LineController, LineElement, LinearScale, PointElement, Tooltip,
} from 'chart.js';

Chart.register(BarController, BarElement, LineController, LineElement, PointElement, CategoryScale, LinearScale,
  DoughnutController, ArcElement, Filler, Legend, Tooltip);

// Recessive chart chrome for the dark surface; series colors come from the validated --series-* tokens.
Chart.defaults.color = '#a3a3a3';
Chart.defaults.borderColor = 'rgba(64, 64, 64, 0.6)';
Chart.defaults.font.family = 'Roboto, system-ui, sans-serif';
Chart.defaults.font.size = 11;
Chart.defaults.animation = false;

export const SERIES = ['#338ced', '#e76624', '#00a888', '#d28e05', '#e24d8b', '#0aac23', '#9887ef', '#eb6263'];

export interface ChartSeries {
  label: string;
  data: (number | null)[];
  color: string;
  fill?: boolean;
  stack?: string;
}

/**
 * Thin Chart.js wrapper: one y-axis per chart (never dual-axis), index-mode tooltip listing every
 * series at the hovered x, thin 2px lines, 4px rounded bar ends, legend only when >= 2 series.
 */
@Component({
  selector: 'app-chart',
  template: `<div class="wrap" [style.height.px]="height()"><canvas #canvas [attr.aria-label]="ariaLabel()" role="img"></canvas></div>`,
  styles: `:host { display: block; } .wrap { position: relative; width: 100%; }`,
})
export class ChartView implements AfterViewInit, OnDestroy {
  readonly type = input<'line' | 'bar' | 'doughnut'>('line');
  readonly labels = input<string[]>([]);
  readonly series = input<ChartSeries[]>([]);
  readonly height = input(220);
  readonly stacked = input(false);
  readonly horizontal = input(false);
  readonly yMax = input<number | undefined>(undefined);
  readonly yLabel = input('');
  readonly unit = input('');
  readonly ariaLabel = input('Chart');

  private canvas = viewChild.required<ElementRef<HTMLCanvasElement>>('canvas');
  private chart: Chart | null = null;

  constructor() {
    effect(() => {
      const cfg = this.config();
      if (!this.chart) return;
      this.chart.data = cfg.data;
      this.chart.options = cfg.options!;
      this.chart.update('none');
    });
  }

  ngAfterViewInit() {
    this.chart = new Chart(this.canvas().nativeElement, this.config());
  }

  ngOnDestroy() {
    this.chart?.destroy();
    this.chart = null;
  }

  private config(): ChartConfiguration {
    const type = this.type();
    const series = this.series();
    const unit = this.unit();
    const multi = series.length > 1;
    if (type === 'doughnut') {
      const s = series[0];
      return {
        type: 'doughnut',
        data: { labels: this.labels(), datasets: [{ label: s?.label ?? '', data: s?.data ?? [], backgroundColor: SERIES, borderColor: '#161616', borderWidth: 2 }] },
        options: {
          responsive: true, maintainAspectRatio: false, cutout: '68%',
          plugins: { legend: { position: 'right', labels: { boxWidth: 10, boxHeight: 10, usePointStyle: true, pointStyle: 'rectRounded' } },
            tooltip: { callbacks: { label: (c: any) => ` ${c.formattedValue}${unit} · ${c.label}` } } },
        } as any,
      };
    }
    const datasets = series.map((s) => type === 'bar'
      ? { type: 'bar' as const, label: s.label, data: s.data, backgroundColor: s.color, borderColor: 'transparent',
          borderRadius: 4, borderSkipped: 'start' as const, stack: s.stack, maxBarThickness: 28, categoryPercentage: 0.8, barPercentage: 0.9 }
      : { type: 'line' as const, label: s.label, data: s.data, borderColor: s.color, borderWidth: 2, pointRadius: 0,
          pointHoverRadius: 4, pointHoverBorderWidth: 2, pointHoverBorderColor: '#161616', pointBackgroundColor: s.color,
          tension: 0.25, fill: s.fill ? 'origin' : false, backgroundColor: s.color + '22', spanGaps: true });
    const valueAxis = {
      beginAtZero: true, max: this.yMax(), stacked: this.stacked(),
      grid: { color: 'rgba(64, 64, 64, 0.55)' }, border: { display: false },
      title: { display: !!this.yLabel(), text: this.yLabel() },
      ticks: { maxTicksLimit: 6 },
    };
    const catAxis = { stacked: this.stacked(), grid: { display: false }, ticks: { maxTicksLimit: 8, maxRotation: 0, autoSkip: true } };
    const horizontal = this.horizontal();
    return {
      type,
      data: { labels: this.labels(), datasets: datasets as any },
      options: {
        responsive: true, maintainAspectRatio: false,
        indexAxis: horizontal ? 'y' : 'x',
        interaction: { mode: 'index', intersect: false, axis: horizontal ? 'y' : 'x' },
        plugins: {
          legend: { display: multi, align: 'start', labels: { boxWidth: 14, boxHeight: type === 'line' ? 2 : 10, usePointStyle: false } },
          tooltip: {
            backgroundColor: '#050505', borderColor: '#2a2a2a', borderWidth: 1, padding: 10, titleColor: '#ededed',
            bodyColor: '#ededed', boxWidth: 10, boxHeight: 2,
            callbacks: { label: (c: any) => ` ${c.formattedValue}${unit}  ${c.dataset.label ?? ''}` },
          },
        },
        scales: horizontal ? { x: valueAxis, y: catAxis } : { x: catAxis, y: valueAxis },
      } as any,
    };
  }
}
