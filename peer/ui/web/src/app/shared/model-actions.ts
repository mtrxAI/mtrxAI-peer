import { Component, inject, input, signal } from '@angular/core';
import { MatButtonModule } from '@angular/material/button';
import { MatIconModule } from '@angular/material/icon';
import { MatTooltipModule } from '@angular/material/tooltip';
import { ModelEntry } from '../core/types';
import { StatusStore } from '../core/status.store';
import { Notify } from '../core/notify';
import { canManageLocally, supportsLoad } from '../core/model-index';

/** Load / unload / delete buttons for a model on a local Ollama or inference-cell server. */
@Component({
  selector: 'app-model-actions',
  imports: [MatButtonModule, MatIconModule, MatTooltipModule],
  template: `
    @if (manage()) {
      @if (supports()) {
        @if (model()._status?.loaded) {
          <button mat-icon-button (click)="act('unload')" [disabled]="busy()" matTooltip="Unload from memory"><mat-icon svgIcon="eject" /></button>
        } @else {
          <button mat-icon-button (click)="act('load')" [disabled]="busy()" matTooltip="Load into memory"><mat-icon svgIcon="play_arrow" /></button>
        }
      }
      <button mat-icon-button (click)="remove()" [disabled]="busy()" matTooltip="Delete from disk"><mat-icon svgIcon="delete" /></button>
    }
  `,
  styles: `:host { display: inline-flex; }`,
})
export class ModelActions {
  readonly model = input.required<ModelEntry>();
  private store = inject(StatusStore);
  private notify = inject(Notify);
  readonly busy = signal(false);
  manage = () => canManageLocally(this.model());
  supports = () => supportsLoad(this.model());

  async act(a: 'load' | 'unload') {
    this.busy.set(true);
    await this.notify.run(() => this.store.modelAction(this.model().name, a), (a === 'load' ? 'Loaded ' : 'Unloaded ') + this.model().name, 'Failed to ' + a);
    this.busy.set(false);
  }

  async remove() {
    const m = this.model();
    const ok = await this.notify.confirm({
      title: `Delete ${m.name}?`, danger: true, confirm: 'Delete',
      message: (m._status?.loaded ? 'It is loaded right now and will be unloaded. ' : '') + 'The model files are removed from this server.',
    });
    if (!ok) return;
    this.busy.set(true);
    await this.notify.run(() => this.store.modelAction(m.name, 'delete'), 'Deleted ' + m.name, 'Delete failed');
    this.busy.set(false);
  }
}
