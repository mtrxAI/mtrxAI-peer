import { Component, input, output } from '@angular/core';
import { MatButtonModule } from '@angular/material/button';

/** Ends the work under way; sits where the send button is. */
@Component({
  selector: 'app-stop-button',
  imports: [MatButtonModule],
  template: `<button mat-flat-button type="button" (click)="stop.emit()" [disabled]="stopping()"><span class="square" aria-hidden="true"></span>{{ stopping() ? 'Stopping…' : 'Stop' }}</button>`,
  styles: `
    :host { flex: none; }
    button { --mat-button-filled-container-color: var(--app-bad); --mat-button-filled-label-text-color: #1c0505; --mat-button-filled-ripple-color: rgba(0,0,0,.15); }
    .square { display: inline-block; width: 11px; height: 11px; margin-right: 8px; border-radius: 2px; background: currentColor; }
    @media (max-width: 600px) { button { --mat-button-filled-horizontal-padding: 14px; } .square { margin-right: 6px; } }
  `,
})
export class StopButton {
  readonly stopping = input(false);
  readonly stop = output<void>();
}
