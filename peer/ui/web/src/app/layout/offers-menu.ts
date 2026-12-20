import { Component, computed, inject } from '@angular/core';
import { MatMenuModule } from '@angular/material/menu';
import { MatIconModule } from '@angular/material/icon';
import { MatButtonModule } from '@angular/material/button';
import { MatBadgeModule } from '@angular/material/badge';
import { MatTooltipModule } from '@angular/material/tooltip';
import { StatusStore } from '../core/status.store';
import { OffersPanel } from '../shared/offers-panel';

/** Bell in the top bar: requests from the network that wait for this peer's approval. */
@Component({
  selector: 'app-offers-menu',
  imports: [MatMenuModule, MatIconModule, MatButtonModule, MatBadgeModule, MatTooltipModule, OffersPanel],
  template: `
    <button mat-icon-button [matMenuTriggerFor]="m" [matTooltip]="count() ? count() + ' request(s) waiting for you' : 'No requests waiting'" aria-label="Requests">
      <mat-icon [svgIcon]="count() ? 'notifications_active' : 'notifications'" [matBadge]="count() || null" matBadgeColor="warn" matBadgeSize="small" />
    </button>
    <mat-menu #m="matMenu" xPosition="before" class="offers-menu">
      <div class="wrap" (click)="$event.stopPropagation()">
        <div class="h">Requests waiting for you</div>
        <app-offers-panel compact />
      </div>
    </mat-menu>
  `,
  styles: `.wrap { padding: 4px 12px 8px; min-width: 320px; max-width: 420px; } .h { font: var(--mat-sys-title-small); padding: 8px 0; }`,
})
export class OffersMenu {
  private store = inject(StatusStore);
  readonly count = computed(() => this.store.pendingOffers());
}
