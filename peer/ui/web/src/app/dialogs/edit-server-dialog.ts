import { Component, inject, signal } from '@angular/core';
import { FormsModule } from '@angular/forms';
import { MAT_DIALOG_DATA, MatDialogModule, MatDialogRef } from '@angular/material/dialog';
import { MatButtonModule } from '@angular/material/button';
import { MatFormFieldModule } from '@angular/material/form-field';
import { MatInputModule } from '@angular/material/input';
import { LlmServer } from '../core/types';
import { StatusStore } from '../core/status.store';
import { errMsg } from '../core/api';

@Component({
  selector: 'app-edit-server-dialog',
  imports: [FormsModule, MatDialogModule, MatButtonModule, MatFormFieldModule, MatInputModule],
  template: `
    <h2 mat-dialog-title>Server credentials</h2>
    <mat-dialog-content class="stack">
      <div><div class="title" style="text-transform: capitalize">{{ srv.label || srv.kind }}</div><div class="mono small muted break">{{ srv.url }}</div></div>
      <mat-form-field><mat-label>API key</mat-label><input matInput type="password" [(ngModel)]="apiKey" autocomplete="off"
        [placeholder]="srv.has_api_key ? 'A key is stored: leave empty to remove it' : 'Optional'" />
        <mat-hint>Used by custom endpoints and authenticated backends. Saving with an empty field clears the stored key.</mat-hint></mat-form-field>
      @if (isCell) {
        <mat-form-field><mat-label>Admin token</mat-label><input matInput type="password" [(ngModel)]="adminToken" autocomplete="off"
          [placeholder]="srv.has_admin_token ? 'A token is stored: leave empty to remove it' : 'Optional'" />
          <mat-hint>The inference-cell CELL_ADMIN_TOKEN, needed to pull models.</mat-hint></mat-form-field>
      }
      @if (error()) { <p class="error-text">{{ error() }}</p> }
    </mat-dialog-content>
    <mat-dialog-actions align="end">
      <button mat-button mat-dialog-close>Cancel</button>
      <button mat-flat-button (click)="save()" [disabled]="busy()">Save</button>
    </mat-dialog-actions>
  `,
})
export class EditServerDialog {
  readonly srv = inject<LlmServer>(MAT_DIALOG_DATA);
  private store = inject(StatusStore);
  private ref = inject(MatDialogRef<EditServerDialog>);
  readonly isCell = ['inference-cell', 'inference_cell'].includes((this.srv.kind || '').toLowerCase());
  apiKey = '';
  adminToken = '';
  readonly busy = signal(false);
  readonly error = signal('');

  async save() {
    this.busy.set(true);
    try {
      await this.store.setServerSecrets(this.srv.id, this.apiKey.trim() || null, this.isCell ? this.adminToken.trim() || null : undefined);
      this.ref.close(true);
    } catch (e) {
      this.error.set(errMsg(e));
    } finally {
      this.busy.set(false);
    }
  }
}
