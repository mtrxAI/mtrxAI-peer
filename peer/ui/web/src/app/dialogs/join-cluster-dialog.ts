import { Component } from '@angular/core';
import { MatDialogModule } from '@angular/material/dialog';
import { MatButtonModule } from '@angular/material/button';
import { ClusterJoinForm } from '../shared/cluster-join-form';

@Component({
  selector: 'app-join-cluster-dialog',
  imports: [MatDialogModule, MatButtonModule, ClusterJoinForm],
  template: `
    <h2 mat-dialog-title>Add a cluster</h2>
    <mat-dialog-content><app-cluster-join-form /></mat-dialog-content>
    <mat-dialog-actions align="end"><button mat-button mat-dialog-close>Close</button></mat-dialog-actions>
  `,
})
export class JoinClusterDialog {}
