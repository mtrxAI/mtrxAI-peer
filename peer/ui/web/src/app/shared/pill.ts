import { Component, input } from '@angular/core';
import { MatIconModule } from '@angular/material/icon';
import { Tone } from '../core/format';

/** Status pill: tone color + label (+ optional icon), so state is never conveyed by color alone. */
@Component({
  selector: 'app-pill',
  imports: [MatIconModule],
  template: `@if (icon()) { <mat-icon [svgIcon]="icon()!" /> }<span><ng-content /></span>`,
  host: { '[class]': '"pill tone-" + tone()', '[attr.title]': 'hint() || null' },
  styles: `
    :host { display: inline-flex; align-items: center; gap: 4px; height: 22px; padding: 0 8px; border-radius: 11px;
      font: var(--mat-sys-label-small); letter-spacing: 0.02em; white-space: nowrap; border: 1px solid transparent; }
    mat-icon { width: 14px; height: 14px; font-size: 14px; }
    :host(.tone-good) { color: var(--app-good); background: rgba(52, 211, 153, 0.12); border-color: rgba(52, 211, 153, 0.25); }
    :host(.tone-warn) { color: var(--app-warn); background: rgba(251, 191, 36, 0.12); border-color: rgba(251, 191, 36, 0.25); }
    :host(.tone-bad) { color: var(--app-bad); background: rgba(248, 113, 113, 0.12); border-color: rgba(248, 113, 113, 0.25); }
    :host(.tone-info) { color: var(--app-info); background: rgba(96, 165, 250, 0.12); border-color: rgba(96, 165, 250, 0.25); }
    :host(.tone-accent) { color: #c4b5fd; background: rgba(167, 139, 250, 0.12); border-color: rgba(167, 139, 250, 0.25); }
    :host(.tone-neutral) { color: var(--app-muted); background: rgba(154, 163, 178, 0.1); border-color: rgba(154, 163, 178, 0.2); }
  `,
})
export class Pill {
  readonly tone = input<Tone>('neutral');
  readonly icon = input<string>();
  readonly hint = input<string>();
}
