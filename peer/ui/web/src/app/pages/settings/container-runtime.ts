import { Component, computed, inject, signal } from '@angular/core';
import { FormsModule } from '@angular/forms';
import { MatButtonModule } from '@angular/material/button';
import { MatCardModule } from '@angular/material/card';
import { MatFormFieldModule } from '@angular/material/form-field';
import { MatInputModule } from '@angular/material/input';
import { MatSelectModule } from '@angular/material/select';
import { Containers, runtimeLabel, runtimeName } from '../../core/cell.store';
import { Notify } from '../../core/notify';
import { errMsg, get, put } from '../../core/api';

/** The default container runtime, for the inference cell and for agent sessions. */
@Component({
  selector: 'app-container-runtime',
  imports: [FormsModule, MatButtonModule, MatCardModule, MatFormFieldModule, MatInputModule, MatSelectModule],
  template: `
    <mat-card appearance="outlined" class="panel">
      <div class="panel-head"><h3>Container runtime</h3></div>
      <div class="panel-body">
        @if (found(); as f) {
          <form class="stack" (ngSubmit)="save()">
            <mat-form-field><mat-label>Default runtime</mat-label>
              <mat-select name="rt" [ngModel]="choice()" (ngModelChange)="choice.set($event)">
                <mat-option value="auto">Automatic{{ automatic() ? ' (' + automatic() + ')' : '' }}</mat-option>
                @for (o of options(); track o.id) { <mat-option [value]="o.id">{{ o.label }}</mat-option> }
                <mat-option value="custom">Custom…</mat-option>
              </mat-select>
              <mat-hint>Runs the icell you start in LLM servers, and agents that work in a container.</mat-hint>
            </mat-form-field>
            @if (choice() === 'custom') {
              <mat-form-field><mat-label>Program</mat-label>
                <input matInput class="mono" name="path" [ngModel]="path()" (ngModelChange)="path.set($event)" placeholder="/opt/podman/bin/podman" />
                <mat-hint>Full path of a program that takes the same commands as Docker, Podman or nerdctl.</mat-hint></mat-form-field>
            }
            @if (problem(); as p) { <div class="small error-text break">{{ p }}</div> }
            <div><button mat-flat-button type="submit" [disabled]="saving() || (choice() === 'custom' && !path().trim())">Save</button></div>
          </form>
        } @else if (error()) {
          <div class="error-text">{{ error() }} <button mat-button (click)="load()">Retry</button></div>
        } @else { <div class="small muted">Looking for container runtimes…</div> }
      </div>
    </mat-card>
  `,
  styles: `.mono { font-family: var(--mono); } .break { overflow-wrap: anywhere; }`,
})
export class ContainerRuntimeCard {
  private notify = inject(Notify);
  readonly found = signal<Containers | null>(null);
  readonly error = signal('');
  readonly saving = signal(false);
  readonly choice = signal('auto');
  readonly path = signal('');

  /** What automatic picks now; known only while it is the setting in use. */
  readonly automatic = computed(() => {
    const f = this.found();
    return f && this.saved(f) === 'auto' ? runtimeName(f.default) : '';
  });
  readonly options = computed(() => {
    const f = this.found();
    if (!f) return [];
    const list = f.runtimes.filter((r) => r.id !== 'custom').map((r) => ({ id: r.id, label: runtimeLabel(r) }));
    const saved = this.saved(f);
    if (!['auto', 'custom'].includes(saved) && !list.some((o) => o.id === saved)) list.push({ id: saved, label: runtimeName(saved) + ' (not installed)' });
    return list;
  });
  /** Why the saved choice does not work now. */
  readonly problem = computed(() => {
    const f = this.found();
    if (!f || this.choice() !== this.saved(f)) return '';
    if (!f.runtimes.length) return 'No container runtime found: install Docker or Podman, or choose Custom.';
    if (this.choice() === 'auto') return f.default ? '' : f.runtimes[0].error ?? '';
    return f.runtimes.find((r) => r.id === this.choice())?.error ?? '';
  });

  constructor() { void this.load(); }

  private saved(f: Containers) { return f.custom_path ? 'custom' : f.container_engine; }

  async load() {
    this.error.set('');
    try {
      const f = await get<Containers>('/api/client/containers');
      this.found.set(f);
      this.choice.set(this.saved(f));
      this.path.set(f.custom_path ?? '');
    } catch (e) {
      this.error.set(errMsg(e));
    }
  }

  async save() {
    const f = this.found()!;
    const custom = this.choice() === 'custom';
    const path = this.path().trim();
    // A custom program's kind follows its name, unless the configuration already says it.
    const engine = !custom ? this.choice() : path === f.custom_path ? f.container_engine : 'auto';
    this.saving.set(true);
    const ok = await this.notify.run(
      () => put('/api/client/agent/config', { container_engine: engine, docker_bin: custom ? path : 'docker' }), 'Saved');
    if (ok) await this.load();
    this.saving.set(false);
  }
}
