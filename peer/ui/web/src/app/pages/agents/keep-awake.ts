import { Component, DestroyRef, computed, effect, inject, signal } from '@angular/core';
import { MatButtonModule } from '@angular/material/button';
import { MatCardModule } from '@angular/material/card';
import { MatFormFieldModule } from '@angular/material/form-field';
import { MatIconModule } from '@angular/material/icon';
import { MatMenuModule } from '@angular/material/menu';
import { MatSelectModule } from '@angular/material/select';
import { Notify } from '../../core/notify';
import { AgentsState } from './agents.state';

type Mode = 'auto' | 'always' | 'off';
interface KeepAwake {
  supported: boolean; mode: Mode; idle_minutes: number; awake: boolean; reason?: 'always' | 'agent' | 'device' | 'hold' | null;
  until?: number | null; hold_until?: number | null; error?: string | null;
}
const PATH = '/api/client/agent/keep-awake';
const REFRESH_MS = 60_000;

function clock(ts: number): string {
  const d = new Date(ts * 1000);
  const time = d.toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' });
  return d.toDateString() === new Date().toDateString() ? time : d.toLocaleDateString([], { weekday: 'short' }) + ' ' + time;
}

function describe(k: KeepAwake): string {
  if (k.error) return 'May go to sleep: ' + k.error;
  if (k.mode === 'off') return 'Follows its own sleep settings';
  if (k.reason === 'always') return 'Always stays awake';
  if (k.reason === 'agent') return 'Stays awake while an agent works' + (k.hold_until ? ', at least until ' + clock(k.hold_until) : '');
  return k.until ? 'Stays awake until ' + clock(k.until) : 'May go to sleep';
}

/** Runs `load` every minute while the page is visible. */
function follow(load: () => void) {
  const timer = setInterval(() => { if (!document.hidden) load(); }, REFRESH_MS);
  inject(DestroyRef).onDestroy(() => clearInterval(timer));
}

/** On the phone: whether the paired computer stays awake, and for how long to keep it so. */
@Component({
  selector: 'app-keep-awake-strip',
  imports: [MatButtonModule, MatIconModule, MatMenuModule],
  template: `
    @if (k(); as k) {
      <div class="strip" [class.warn]="!k.awake && k.mode !== 'off'">
        <mat-icon [svgIcon]="k.awake ? 'coffee' : 'bedtime'" />
        <div class="text"><span class="name">{{ state.targetName() }}</span><span class="small muted">{{ text() }}</span></div>
        @if (k.mode === 'auto') { <button mat-stroked-button [matMenuTriggerFor]="menu">Keep awake</button> }
      </div>
    }
    <mat-menu #menu="matMenu">
      @for (h of hours; track h) { <button mat-menu-item (click)="hold(h * 60)">For {{ h }} {{ h === 1 ? 'hour' : 'hours' }}</button> }
      <button mat-menu-item (click)="hold(0)">Let it sleep when no agent works</button>
    </mat-menu>`,
  styles: `
    .strip { display: flex; align-items: center; gap: 12px; padding: 8px 12px; border: 1px solid var(--app-border); border-radius: 10px; background: var(--app-card); }
    .strip mat-icon { flex: none; color: var(--app-good); }
    .strip.warn mat-icon { color: var(--app-warn); }
    .text { flex: 1; min-width: 0; display: flex; flex-direction: column; }
    .name { font: var(--mat-sys-title-small); }
    button { flex: none; }`,
})
export class KeepAwakeStrip {
  readonly state = inject(AgentsState);
  private notify = inject(Notify);
  readonly k = signal<KeepAwake | null>(null);
  readonly text = computed(() => describe(this.k()!));
  readonly hours = [1, 4, 8, 24];

  constructor() {
    effect(() => { this.state.info(); this.state.target(); void this.load(); });
    follow(() => void this.load());
  }

  private async load() {
    const target = this.state.target();
    let k: KeepAwake | null = null;
    // Computers with an older version do not answer this call.
    try { k = await this.state.api<KeepAwake>('GET', PATH); } catch { /* nothing to show */ }
    if (target === this.state.target()) this.k.set(k?.supported ? k : null);
  }

  async hold(minutes: number) {
    await this.notify.run(async () => this.k.set(await this.state.api<KeepAwake>('POST', PATH, { minutes })));
  }
}

/** On the computer: when it may go to sleep. */
@Component({
  selector: 'app-keep-awake-card',
  imports: [MatCardModule, MatFormFieldModule, MatSelectModule],
  template: `
    @if (k(); as k) {
      <mat-card appearance="outlined" class="panel">
        <div class="panel-head"><h3>Keep this computer awake</h3></div>
        <div class="panel-body stack">
          <p class="small muted">Your phone cannot reach this computer once it is asleep.</p>
          <mat-form-field><mat-label>Keep awake</mat-label>
            <mat-select [value]="k.mode" (selectionChange)="save($event.value, k.idle_minutes)">
              <mat-option value="auto">While agents or your phone use it (recommended)</mat-option>
              <mat-option value="always">Always, while mtrxAI is open</mat-option>
              <mat-option value="off">Never, use the computer's own settings</mat-option>
            </mat-select></mat-form-field>
          @if (k.mode === 'auto') {
            <mat-form-field><mat-label>After the phone was last used, stay awake for</mat-label>
              <mat-select [value]="k.idle_minutes" (selectionChange)="save(k.mode, $event.value)">
                @for (m of idle(); track m) { <mat-option [value]="m">{{ duration(m) }}</mat-option> }
              </mat-select></mat-form-field>
          }
          <p class="small" [class.error-text]="k.error">Now: {{ text() }}.</p>
          <p class="small muted">The screen can still turn off. Closing the lid or choosing Sleep still puts the computer to sleep. Keep a laptop plugged in: on battery it may go to sleep anyway.</p>
        </div>
      </mat-card>
    }`,
})
export class KeepAwakeCard {
  private state = inject(AgentsState);
  private notify = inject(Notify);
  readonly k = signal<KeepAwake | null>(null);
  readonly text = computed(() => describe(this.k()!));
  readonly idle = computed(() => [...new Set([30, 60, 120, 240, 480, this.k()!.idle_minutes])].sort((a, b) => a - b));

  constructor() {
    void this.load();
    follow(() => void this.load());
  }

  duration(m: number) { return m % 60 ? m + ' minutes' : m === 60 ? '1 hour' : m / 60 + ' hours'; }

  private async load() {
    try {
      const k = await this.state.localApi<KeepAwake>('GET', PATH);
      this.k.set(k.supported ? k : null);
    } catch { this.k.set(null); }
  }

  async save(mode: Mode, idle_minutes: number) {
    await this.notify.run(() => this.state.localApi('PUT', '/api/client/agent/config', { keep_awake: { mode, idle_minutes } }), 'Saved');
    await this.load();
  }
}
