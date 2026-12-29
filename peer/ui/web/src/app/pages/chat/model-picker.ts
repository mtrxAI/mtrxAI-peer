import { Component, computed, input, output, signal } from '@angular/core';
import { MatMenuModule } from '@angular/material/menu';
import { MatIconModule } from '@angular/material/icon';
import { MatButtonModule } from '@angular/material/button';
import { ChatModel } from '../../core/types';

/** Model chooser grouped by where the model runs, with a filter box and, for agents, multi-model profiles. */
@Component({
  selector: 'app-model-picker',
  imports: [MatMenuModule, MatIconModule, MatButtonModule],
  template: `
    <button mat-stroked-button class="trigger" [class.small]="small()" [matMenuTriggerFor]="menu" (menuOpened)="focus(); opened.emit()" [attr.aria-label]="'Model: ' + text() + '. Change'">
      @if (!small()) { <mat-icon [svgIcon]="icon(selected())" /> }
      <span class="ellipsis">{{ text() }}</span>
      <mat-icon svgIcon="arrow_drop_down" iconPositionEnd />
    </button>
    <mat-menu #menu="matMenu" class="model-menu">
      <div class="filter" (click)="$event.stopPropagation()" (keydown)="$event.stopPropagation()">
        <input #f type="search" placeholder="Filter models…" [value]="q()" (input)="q.set($any($event.target).value)" />
      </div>
      @if (shownProfiles().length) {
        <div class="group">A model per task</div>
        @for (p of shownProfiles(); track p.id) {
          <button mat-menu-item (click)="pickProfile.emit(p.id)" [class.sel]="p.id === profile()"><mat-icon svgIcon="account_tree" /><span class="name">{{ p.name }}</span></button>
        }
      }
      @for (g of groups(); track g.label) {
        <div class="group">{{ g.label }}</div>
        @for (m of g.items; track m.name) {
          <button mat-menu-item (click)="pick.emit(m.name)" [class.sel]="!profile() && m.name === value()">
            <mat-icon [svgIcon]="icon(m)" />
            <span class="name">{{ m.name }}</span>
            <span class="src">{{ m.source_label || m.source_kind }}@if (m.vision) { · vision }</span>
          </button>
        }
      }
      @if (!groups().length && !shownProfiles().length) { <div class="group">No models available</div> }
    </mat-menu>
  `,
  styles: `
    :host { display: block; min-width: 0; }
    .trigger { max-width: 100%; justify-content: flex-start; }
    .trigger ::ng-deep .mdc-button__label { min-width: 0; display: flex; }
    .trigger .ellipsis { max-width: 320px; }
    .trigger.small { height: 26px; padding: 0 4px 0 10px; font: var(--mat-sys-body-small); color: inherit; }
    .trigger.small mat-icon { width: 18px; height: 18px; margin: 0 0 0 2px; }
    .filter { padding: 8px 12px; }
    .filter input { width: 100%; box-sizing: border-box; background: var(--mat-sys-surface-container-lowest); border: 1px solid var(--app-border); border-radius: 8px; padding: 8px 10px; color: inherit; outline: none; }
    .filter input:focus { border-color: var(--mat-sys-primary); }
    .group { padding: 8px 16px 4px; font: var(--mat-sys-label-small); text-transform: uppercase; letter-spacing: .08em; color: var(--app-subtle); }
    .name { margin-right: 10px; }
    .src { color: var(--app-muted); font: var(--mat-sys-body-small); }
    .sel { background: rgba(59,130,246,.12); }
  `,
})
export class ModelPicker {
  readonly models = input<ChatModel[]>([]);
  readonly value = input('');
  /** Shown on the button instead of the chosen model's name, also when that model is not listed. */
  readonly label = input('');
  readonly small = input(false);
  /** Name of the peer that lists the models. */
  readonly on = input('this peer');
  readonly profiles = input<{ id: string; name: string }[]>([]);
  readonly profile = input('');
  readonly pick = output<string>();
  readonly pickProfile = output<string>();
  readonly opened = output<void>();
  readonly q = signal('');
  readonly selected = computed(() => this.models().find((m) => m.name === this.value()) ?? null);
  readonly text = computed(() => this.label() || this.selected()?.name || 'Choose a model');
  readonly shownProfiles = computed(() => this.profiles().filter((p) => p.name.toLowerCase().includes(this.q().trim().toLowerCase())));
  readonly groups = computed(() => {
    const q = this.q().trim().toLowerCase();
    const list = this.models().filter((m) => !q || [m.name, m.source_label, m.source_kind, m.location].some((x) => (x || '').toLowerCase().includes(q)));
    const local = list.filter((m) => m.location === 'local');
    const remote = list.filter((m) => m.location !== 'local');
    return [{ label: 'On ' + this.on(), items: local }, { label: 'From the network', items: remote }].filter((g) => g.items.length);
  });
  icon(m: ChatModel | null) {
    if (!m) return 'deployed_code';
    return m.location === 'local' ? 'computer' : 'cloud';
  }
  focus() {
    setTimeout(() => (document.querySelector('.model-menu .filter input') as HTMLInputElement | null)?.focus(), 50);
  }
}
