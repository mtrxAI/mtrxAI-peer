import { Component, inject, signal } from '@angular/core';
import { MAT_DIALOG_DATA, MatDialogModule, MatDialogRef } from '@angular/material/dialog';
import { MatButtonModule } from '@angular/material/button';
import { AttestationRule } from '../shared/attestation-rule';
import { StatusStore } from '../core/status.store';
import { Notify } from '../core/notify';
import { errMsg } from '../core/api';

/** Change who a cluster accepts. Only offered to the service that created it. */
@Component({
  selector: 'app-cluster-rules-dialog',
  imports: [MatDialogModule, MatButtonModule, AttestationRule],
  template: `
    <h2 mat-dialog-title>Who can join {{ data.name }}</h2>
    <mat-dialog-content class="stack">
      <app-attestation-rule [(flags)]="flags" />
      <p class="small muted">The change applies at once: connected peers that do not meet it are disconnected.</p>
      @if (error()) { <p class="error-text small">{{ error() }}</p> }
    </mat-dialog-content>
    <mat-dialog-actions align="end">
      <button mat-button mat-dialog-close>Cancel</button>
      <button mat-flat-button (click)="save()" [disabled]="busy() || flags() === data.flags">Save</button>
    </mat-dialog-actions>
  `,
  styles: `p { margin: 0; }`,
})
export class ClusterRulesDialog {
  readonly data = inject<{ id: string; name: string; flags: number }>(MAT_DIALOG_DATA);
  private ref = inject(MatDialogRef);
  private store = inject(StatusStore);
  private notify = inject(Notify);
  readonly flags = signal(this.data.flags);
  readonly busy = signal(false);
  readonly error = signal('');

  async save() {
    this.busy.set(true);
    this.error.set('');
    try {
      await this.store.setClusterRules(this.data.id, this.flags());
      this.notify.ok('Cluster rules updated');
      this.ref.close();
    } catch (e) { this.error.set(errMsg(e)); } finally { this.busy.set(false); }
  }
}
