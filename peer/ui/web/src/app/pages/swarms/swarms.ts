import { Component, OnDestroy, inject, input } from '@angular/core';
import { MatDialog } from '@angular/material/dialog';
import { MatCardModule } from '@angular/material/card';
import { MatButtonModule } from '@angular/material/button';
import { MatIconModule } from '@angular/material/icon';
import { StatusStore } from '../../core/status.store';
import { PageHeader } from '../../shared/page-header';
import { NetworkCard } from '../../shared/network-card';
import { EmptyState } from '../../shared/empty-state';
import { SwarmDialog } from '../../dialogs/swarm-dialog';

@Component({
  selector: 'app-swarms',
  imports: [MatCardModule, MatButtonModule, MatIconModule, PageHeader, NetworkCard, EmptyState],
  template: `
    <div class="page">
      <app-page-header heading="Swarms" icon="bubble_chart" description="Private peer-to-peer meshes joined with a shared token. No lobby, no credits.">
        <button mat-flat-button (click)="add()"><mat-icon svgIcon="add" /> Join or create</button>
      </app-page-header>
      <div class="grid cols-2">
        @for (w of store.swarms(); track w.swarm_id) {
          <app-network-card [entry]="w" kind="swarm" [focused]="focus() === w.swarm_id" />
        } @empty {
          <mat-card appearance="outlined"><app-empty icon="bubble_chart" heading="No swarms" text="Create a swarm and share its token with your own machines or friends to pool models directly.">
            <button mat-flat-button (click)="add()">Join or create a swarm</button></app-empty></mat-card>
        }
      </div>
    </div>
  `,
})
export class SwarmsPage implements OnDestroy {
  readonly store = inject(StatusStore);
  private dialog = inject(MatDialog);
  readonly focus = input<string>();
  private release = this.store.useLive();
  add() { this.dialog.open(SwarmDialog, { width: '520px', maxWidth: '96vw' }); }
  ngOnDestroy() { this.release(); }
}
