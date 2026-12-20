import { Component, input } from '@angular/core';
import { MatIconModule } from '@angular/material/icon';

/** Page title row: icon, title, one-line description, and projected actions on the right. */
@Component({
  selector: 'app-page-header',
  imports: [MatIconModule],
  template: `
    <div class="ph">
      @if (icon()) { <span class="ph-icon"><mat-icon [svgIcon]="icon()!" /></span> }
      <div class="ph-text">
        <h1>{{ heading() }}</h1>
        @if (description()) { <p>{{ description() }}</p> }
      </div>
      <div class="ph-actions"><ng-content /></div>
    </div>
  `,
  styles: `
    .ph { display: flex; align-items: center; gap: 14px; flex-wrap: wrap; }
    .ph-icon { width: 40px; height: 40px; border-radius: 12px; display: grid; place-items: center;
      background: color-mix(in srgb, var(--mat-sys-primary) 14%, transparent); color: var(--mat-sys-primary); }
    .ph-text { flex: 1 1 240px; min-width: 0; }
    h1 { margin: 0; font: var(--mat-sys-headline-small); }
    p { margin: 2px 0 0; color: var(--app-muted); font: var(--mat-sys-body-medium); }
    .ph-actions { display: flex; gap: 8px; align-items: center; flex-wrap: wrap; }
  `,
})
export class PageHeader {
  readonly heading = input.required<string>();
  readonly description = input<string>();
  readonly icon = input<string>();
}
