import { Component } from '@angular/core';
import { MatDialogModule } from '@angular/material/dialog';
import { MatButtonModule } from '@angular/material/button';
import { ServerPicker } from '../shared/server-picker';

@Component({
  selector: 'app-add-server-dialog',
  imports: [MatDialogModule, MatButtonModule, ServerPicker],
  template: `
    <h2 mat-dialog-title>Add an LLM server</h2>
    <mat-dialog-content><app-server-picker /></mat-dialog-content>
    <mat-dialog-actions align="end"><button mat-flat-button mat-dialog-close>Done</button></mat-dialog-actions>
  `,
})
export class AddServerDialog {}
