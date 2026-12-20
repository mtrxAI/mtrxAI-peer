import { Component, input } from '@angular/core';
import { MatIconModule } from '@angular/material/icon';
import { RouterLink } from '@angular/router';

/** KPI tile: label, headline value, optional sub-line. Clickable when `link` is set. */
@Component({
  selector: 'app-stat',
  imports: [MatIconModule, RouterLink],
  template: `
    @if (link()) {
      <a class="tile link" [routerLink]="link()">
        <div class="top">@if (icon()) {<mat-icon [svgIcon]="icon()!" />}<span class="lbl">{{ label() }}</span></div>
        <div class="val" [class]="tone()">{{ value() }}</div>
        @if (sub()) { <div class="sub">{{ sub() }}</div> }
      </a>
    } @else {
      <div class="tile">
        <div class="top">@if (icon()) {<mat-icon [svgIcon]="icon()!" />}<span class="lbl">{{ label() }}</span></div>
        <div class="val" [class]="tone()">{{ value() }}</div>
        @if (sub()) { <div class="sub">{{ sub() }}</div> }
      </div>
    }
  `,
  styles: `
    .tile { display: block; text-decoration: none; color: inherit; background: var(--app-card); border: 1px solid var(--app-border);
      border-radius: 12px; padding: 14px 16px; height: 100%; box-sizing: border-box; transition: border-color .15s, background .15s; }
    .tile.link:hover { border-color: color-mix(in srgb, var(--mat-sys-primary) 60%, var(--app-border)); background: #1c1c1c; }
    .top { display: flex; align-items: center; gap: 6px; color: var(--app-muted); }
    .top mat-icon { width: 18px; height: 18px; }
    .lbl { font: var(--mat-sys-label-medium); text-transform: uppercase; letter-spacing: .06em; }
    .val { font: var(--mat-sys-headline-small); font-weight: 500; margin-top: 6px; font-variant-numeric: tabular-nums; }
    .val.good { color: var(--app-good); } .val.bad { color: var(--app-bad); } .val.warn { color: var(--app-warn); }
    .sub { font: var(--mat-sys-body-small); color: var(--app-muted); margin-top: 2px; }
  `,
})
export class StatTile {
  readonly label = input.required<string>();
  readonly value = input.required<string | number>();
  readonly sub = input<string>();
  readonly icon = input<string>();
  readonly link = input<string>();
  readonly tone = input<'' | 'good' | 'bad' | 'warn'>('');
}
