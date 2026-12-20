import { Component, inject, signal } from '@angular/core';
import { FormsModule } from '@angular/forms';
import { MAT_DIALOG_DATA, MatDialogModule, MatDialogRef } from '@angular/material/dialog';
import { MatButtonModule } from '@angular/material/button';
import { MatFormFieldModule } from '@angular/material/form-field';
import { MatInputModule } from '@angular/material/input';
import { StatusStore } from '../core/status.store';
import { errMsg } from '../core/api';

@Component({
  selector: 'app-report-peer-dialog',
  imports: [FormsModule, MatDialogModule, MatButtonModule, MatFormFieldModule, MatInputModule],
  template: `
    <h2 mat-dialog-title>Report a malicious peer</h2>
    <mat-dialog-content class="stack">
      <code class="small break">{{ peerId }}</code>
      <p class="small muted">The report goes to the lobby; after 10 unique reports the peer is banned network-wide. It is also blocked on this peer right away.</p>
      <mat-form-field><mat-label>What happened?</mat-label><textarea matInput rows="4" [(ngModel)]="message" required></textarea></mat-form-field>
      @if (error()) { <p class="error-text">{{ error() }}</p> }
    </mat-dialog-content>
    <mat-dialog-actions align="end">
      <button mat-button mat-dialog-close>Cancel</button>
      <button mat-flat-button class="danger" (click)="submit()" [disabled]="!message.trim() || busy()">Report and block</button>
    </mat-dialog-actions>
  `,
  styles: `.danger { --mat-button-filled-container-color: var(--mat-sys-error); --mat-button-filled-label-text-color: var(--mat-sys-on-error); } p { margin: 0; }`,
})
export class ReportPeerDialog {
  readonly peerId = inject<string>(MAT_DIALOG_DATA);
  private store = inject(StatusStore);
  private ref = inject(MatDialogRef<ReportPeerDialog>);
  message = '';
  readonly busy = signal(false);
  readonly error = signal('');

  async submit() {
    this.busy.set(true);
    try {
      await this.store.reportPeer(this.peerId, this.message.trim());
      this.ref.close(true);
    } catch (e) {
      this.error.set(errMsg(e));
    } finally {
      this.busy.set(false);
    }
  }
}
