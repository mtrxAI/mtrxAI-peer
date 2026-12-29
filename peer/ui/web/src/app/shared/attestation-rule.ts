import { Component, model } from '@angular/core';
import { MatCheckboxModule } from '@angular/material/checkbox';

const BUILD = 1;
const ICELL = 2;

/** What a cluster or swarm requires of its peers, as `required_attestation_flags`. */
@Component({
  selector: 'app-attestation-rule',
  imports: [MatCheckboxModule],
  template: `
    <mat-checkbox [checked]="has(${BUILD})" (change)="set(${BUILD}, $event.checked)">Require attested peers
      <span class="small muted block">Only peers that prove they run an official mtrxAI build.</span></mat-checkbox>
    <mat-checkbox [checked]="has(${ICELL})" (change)="set(${ICELL}, $event.checked)">Require an attested icell to serve models
      <span class="small muted block">Prompts only go to icells that prove, with a TPM, that nobody changed them.</span></mat-checkbox>
    @if (!has(${BUILD})) { <p class="small muted">Without the first one, each user's “Allow unattested peers” setting decides.</p> }
  `,
  styles: `:host { display: flex; flex-direction: column; gap: 8px; margin: 8px 0; } .block { display: block; } p { margin: 0; }`,
})
export class AttestationRule {
  readonly flags = model.required<number>();
  has = (bit: number) => (this.flags() & bit) !== 0;
  set(bit: number, on: boolean) { this.flags.set(on ? this.flags() | bit : this.flags() & ~bit); }
}
