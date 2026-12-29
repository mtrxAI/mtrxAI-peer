import { Component, inject, signal } from '@angular/core';
import { FormsModule } from '@angular/forms';
import { MatDialogModule } from '@angular/material/dialog';
import { MatButtonModule } from '@angular/material/button';
import { MatButtonToggleModule } from '@angular/material/button-toggle';
import { MatFormFieldModule } from '@angular/material/form-field';
import { MatInputModule } from '@angular/material/input';
import { MatIconModule } from '@angular/material/icon';
import { AttestationRule } from '../shared/attestation-rule';
import { StatusStore } from '../core/status.store';
import { Notify } from '../core/notify';
import { errMsg } from '../core/api';

@Component({
  selector: 'app-swarm-dialog',
  imports: [FormsModule, MatDialogModule, MatButtonModule, MatButtonToggleModule, MatFormFieldModule, MatInputModule, MatIconModule, AttestationRule],
  template: `
    <h2 mat-dialog-title>Add a swarm</h2>
    <mat-dialog-content class="stack">
      <p class="small muted">A swarm is a private P2P mesh: everyone with the token can join. No lobby credits are used.</p>
      <mat-button-toggle-group [(ngModel)]="mode" hideSingleSelectionIndicator>
        <mat-button-toggle value="join">Join with a token</mat-button-toggle>
        <mat-button-toggle value="create">Create a new swarm</mat-button-toggle>
      </mat-button-toggle-group>
      @if (mode === 'join') {
        <mat-form-field><mat-label>Swarm token</mat-label><input matInput class="mono" [(ngModel)]="token" placeholder="P2P_TOKEN" /></mat-form-field>
      }
      <mat-form-field><mat-label>Name (optional)</mat-label><input matInput [(ngModel)]="name" /></mat-form-field>
      @if (mode === 'create') {
        <app-attestation-rule [(flags)]="flags" />
        <p class="small muted">The rule is part of the token, so it cannot be changed later.</p>
      }
      @if (created(); as c) {
        <div class="ok">
          <div class="label">Swarm created: share this token with the peers you want in it</div>
          <div class="row"><code class="break grow">{{ c }}</code><button mat-icon-button (click)="notify.copy(c, 'Token copied')" aria-label="Copy token"><mat-icon svgIcon="content_copy" /></button></div>
          <div class="small warn">Anyone with the token can join. Treat it like a password.</div>
        </div>
      }
      @if (joined()) { <p class="ok-text small">Joined {{ joined() }}. Connecting to peers…</p> }
      @if (error()) { <p class="error-text small">{{ error() }}</p> }
    </mat-dialog-content>
    <mat-dialog-actions align="end">
      <button mat-button mat-dialog-close>Close</button>
      @if (mode === 'join') { <button mat-flat-button (click)="join()" [disabled]="busy() || !token.trim()">Join swarm</button> }
      @else { <button mat-flat-button (click)="create()" [disabled]="busy()">Create swarm</button> }
    </mat-dialog-actions>
  `,
  styles: `.ok { border: 1px solid var(--app-border); border-radius: 8px; padding: 10px 12px; background: rgba(52,211,153,.06); } .grow { flex: 1; } .warn { color: var(--app-warn); } p { margin: 0; }`,
})
export class SwarmDialog {
  private store = inject(StatusStore);
  readonly notify = inject(Notify);
  mode: 'join' | 'create' = 'join';
  token = '';
  name = '';
  readonly flags = signal(1);
  readonly busy = signal(false);
  readonly error = signal('');
  readonly created = signal('');
  readonly joined = signal('');

  async join() {
    this.busy.set(true);
    this.error.set('');
    try {
      const d = await this.store.joinSwarm(this.token.trim(), this.name.trim() || null);
      this.joined.set(d.name || d.swarm_id);
      this.token = '';
    } catch (e) { this.error.set(errMsg(e)); } finally { this.busy.set(false); }
  }

  async create() {
    this.busy.set(true);
    this.error.set('');
    try {
      const d = await this.store.createSwarm(this.name.trim() || null, this.flags());
      this.created.set(d.p2p_token);
    } catch (e) { this.error.set(errMsg(e)); } finally { this.busy.set(false); }
  }
}
