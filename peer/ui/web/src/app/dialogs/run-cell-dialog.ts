import { Component, computed, inject, signal } from '@angular/core';
import { FormsModule } from '@angular/forms';
import { MatDialogModule, MatDialogRef } from '@angular/material/dialog';
import { MatButtonModule } from '@angular/material/button';
import { MatFormFieldModule } from '@angular/material/form-field';
import { MatProgressBarModule } from '@angular/material/progress-bar';
import { MatSelectModule } from '@angular/material/select';
import { MatSlideToggleModule } from '@angular/material/slide-toggle';
import { RouterLink } from '@angular/router';
import { CellStore, Containers, runtimeLabel } from '../core/cell.store';
import { errMsg, get } from '../core/api';

/** Starts an mtrxAI inference cell (icell) in a container on this computer. */
@Component({
  selector: 'app-run-cell-dialog',
  imports: [FormsModule, RouterLink, MatDialogModule, MatButtonModule, MatFormFieldModule, MatProgressBarModule, MatSelectModule, MatSlideToggleModule],
  template: `
    <h2 mat-dialog-title>Run an icell on this computer</h2>
    <mat-dialog-content class="stack">
      <p class="muted small">icell is the mtrxAI inference cell: llama.cpp in a locked-down container that decrypts requests from other peers by itself. It starts empty, and you then download models into it. Only this computer can reach it.</p>
      @if (!found() && !error()) { <mat-progress-bar mode="indeterminate" /><p class="muted small">Looking for container runtimes…</p> }
      @if (found(); as f) {
        @if (usable().length > 1) {
          <mat-form-field><mat-label>Container runtime</mat-label>
            <mat-select [(ngModel)]="runtime">
              @for (r of f.runtimes; track r.id) { <mat-option [value]="r.id" [disabled]="!!r.error">{{ label(r) }}{{ r.id === f.default ? ' · default' : '' }}</mat-option> }
            </mat-select>
            <mat-hint>Each runtime keeps its own copy of the models. <a class="link" routerLink="/settings" [queryParams]="{ tab: 'general' }" mat-dialog-close>Change the default</a></mat-hint>
          </mat-form-field>
        } @else if (usable()[0]; as r) {
          <div><div class="small muted">Container runtime</div><div>{{ label(r) }}</div></div>
        } @else if (f.runtimes.length) {
          <p class="error-text">No container runtime is available:</p>
        } @else {
          <p class="error-text">No container runtime found. Install Docker or Podman, or set the path of another one in <a class="link" routerLink="/settings" [queryParams]="{ tab: 'general' }" mat-dialog-close>Settings</a>.</p>
        }
        @for (r of f.runtimes; track r.id) { @if (r.error) { <p class="small muted break">{{ r.error }}</p> } }
        @if (cell.info()?.gpu_available && usable().length) {
          <mat-slide-toggle [(ngModel)]="gpu">Use the NVIDIA GPU (larger download)</mat-slide-toggle>
        }
      }
      @if (error()) { <p class="error-text break">{{ error() }}</p> }
    </mat-dialog-content>
    <mat-dialog-actions align="end">
      <button mat-button mat-dialog-close>Cancel</button>
      <button mat-flat-button (click)="run()" [disabled]="busy() || !runtime">Run</button>
    </mat-dialog-actions>
  `,
  styles: `p { margin: 0; white-space: pre-line; } mat-form-field { margin: 8px 0; }`,
})
export class RunCellDialog {
  readonly cell = inject(CellStore);
  private ref = inject(MatDialogRef<RunCellDialog>);
  readonly found = signal<Containers | null>(null);
  readonly usable = computed(() => this.found()?.runtimes.filter((r) => !r.error) ?? []);
  readonly busy = signal(false);
  readonly error = signal('');
  readonly label = runtimeLabel;
  runtime = '';
  gpu = true;

  constructor() { void this.load(); }

  private async load() {
    try {
      const f = await get<Containers>('/api/client/containers');
      this.found.set(f);
      this.runtime = (this.usable().find((r) => r.id === f.default) ?? this.usable()[0])?.id ?? '';
    } catch (e) {
      this.error.set(errMsg(e));
    }
  }

  async run() {
    this.busy.set(true);
    this.error.set('');
    try {
      await this.cell.run(this.runtime, this.gpu);
      this.ref.close(true);
    } catch (e) {
      this.error.set(errMsg(e));
    } finally {
      this.busy.set(false);
    }
  }
}
