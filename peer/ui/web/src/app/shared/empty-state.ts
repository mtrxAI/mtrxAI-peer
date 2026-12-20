import { Component, input } from '@angular/core';
import { MatIconModule } from '@angular/material/icon';

@Component({
  selector: 'app-empty',
  imports: [MatIconModule],
  template: `
    <mat-icon [svgIcon]="icon()" />
    <div class="t">{{ heading() }}</div>
    @if (text()) { <div class="d">{{ text() }}</div> }
    <div class="a"><ng-content /></div>
  `,
  styles: `
    :host { display: flex; flex-direction: column; align-items: center; text-align: center; gap: 6px; padding: 32px 16px; color: var(--app-muted); }
    mat-icon { width: 40px; height: 40px; color: var(--app-subtle); }
    .t { font: var(--mat-sys-title-small); color: var(--mat-sys-on-surface); }
    .d { font: var(--mat-sys-body-small); max-width: 460px; }
    .a { margin-top: 8px; display: flex; gap: 8px; flex-wrap: wrap; justify-content: center; }
    .a:empty { display: none; }
  `,
})
export class EmptyState {
  readonly icon = input('info');
  readonly heading = input.required<string>();
  readonly text = input<string>();
}
