import { Component, OnDestroy, inject, input } from '@angular/core';
import { MatDialog } from '@angular/material/dialog';
import { MatCardModule } from '@angular/material/card';
import { MatButtonModule } from '@angular/material/button';
import { MatIconModule } from '@angular/material/icon';
import { StatusStore } from '../../core/status.store';
import { PageHeader } from '../../shared/page-header';
import { NetworkCard } from '../../shared/network-card';
import { EmptyState } from '../../shared/empty-state';
import { JobsList } from '../../shared/jobs-list';
import { JoinClusterDialog } from '../../dialogs/join-cluster-dialog';

@Component({
  selector: 'app-clusters',
  imports: [MatCardModule, MatButtonModule, MatIconModule, PageHeader, NetworkCard, EmptyState, JobsList],
  template: `
    <div class="page">
      <app-page-header heading="Clusters" icon="hub" description="Groups of peers coordinated by the lobby. Using a model on another peer spends credits; serving one earns them.">
        <button mat-flat-button (click)="add()"><mat-icon svgIcon="add" /> Join or create</button>
      </app-page-header>
      <div class="grid cols-2">
        @for (c of store.clusters(); track c.cluster_id) {
          <app-network-card [entry]="c" kind="cluster" [focused]="focus() === c.cluster_id" />
        } @empty {
          <mat-card appearance="outlined"><app-empty icon="hub" heading="Not in any cluster" text="Join a public continent cluster to reach models shared by other peers, or create a private one for your team.">
            <button mat-flat-button (click)="add()">Join a cluster</button></app-empty></mat-card>
        }
      </div>
      <mat-card appearance="outlined" class="panel">
        <div class="panel-head"><h3>Model requests you sent</h3><span class="spacer"></span><span class="small muted">to clusters and swarms</span></div>
        <div class="panel-body flush"><app-jobs-list kind="network" emptyText="No active requests. Use “Request a model” on a cluster to ask peers to run one." /></div>
      </mat-card>
    </div>
  `,
})
export class ClustersPage implements OnDestroy {
  readonly store = inject(StatusStore);
  private dialog = inject(MatDialog);
  readonly focus = input<string>();
  private release = this.store.useLive();
  add() { this.dialog.open(JoinClusterDialog, { width: '560px', maxWidth: '96vw' }); }
  ngOnDestroy() { this.release(); }
}
