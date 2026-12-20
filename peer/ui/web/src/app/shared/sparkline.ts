import { Component, computed, input } from '@angular/core';

/** Tiny inline trend line (SVG). Decorative companion to a number that is always shown as text. */
@Component({
  selector: 'app-sparkline',
  template: `
    <svg [attr.viewBox]="'0 0 ' + w + ' ' + h" preserveAspectRatio="none" aria-hidden="true">
      @if (area()) { <path [attr.d]="area()" [attr.fill]="color()" fill-opacity="0.14" /> }
      @if (line()) { <path [attr.d]="line()" fill="none" [attr.stroke]="color()" stroke-width="2" vector-effect="non-scaling-stroke" stroke-linejoin="round" /> }
    </svg>
  `,
  styles: `:host { display: block; height: 40px; } svg { width: 100%; height: 100%; display: block; }`,
})
export class Sparkline {
  readonly values = input<number[]>([]);
  readonly color = input('#338ced');
  readonly max = input<number | undefined>(undefined);
  readonly w = 200;
  readonly h = 40;
  private pts = computed(() => {
    const v = this.values();
    if (v.length < 2) return [];
    const max = Math.max(this.max() ?? 0, ...v, 1e-9);
    return v.map((y, i) => [(i / (v.length - 1)) * this.w, this.h - 2 - (y / max) * (this.h - 4)]);
  });
  readonly line = computed(() => this.pts().map((p, i) => (i ? 'L' : 'M') + p[0].toFixed(1) + ' ' + p[1].toFixed(1)).join(' '));
  readonly area = computed(() => (this.pts().length ? this.line() + ` L${this.w} ${this.h} L0 ${this.h} Z` : ''));
}
