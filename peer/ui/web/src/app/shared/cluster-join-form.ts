import { Component, inject, output, signal } from '@angular/core';
import { FormsModule } from '@angular/forms';
import { MatButtonToggleModule } from '@angular/material/button-toggle';
import { MatFormFieldModule } from '@angular/material/form-field';
import { MatInputModule } from '@angular/material/input';
import { MatSelectModule } from '@angular/material/select';
import { MatButtonModule } from '@angular/material/button';
import { MatIconModule } from '@angular/material/icon';
import { StatusStore } from '../core/status.store';
import { Notify } from '../core/notify';
import { AttestationRule } from './attestation-rule';
import { displayClusterName, attestationRule, clusterCreator } from '../core/format';
import { errMsg } from '../core/api';

/** Join a public cluster, join a private one by id, or create a private cluster. */
@Component({
  selector: 'app-cluster-join-form',
  imports: [FormsModule, MatButtonToggleModule, MatFormFieldModule, MatInputModule, MatSelectModule, AttestationRule, MatButtonModule, MatIconModule],
  template: `
    <mat-button-toggle-group [(ngModel)]="mode" hideSingleSelectionIndicator class="modes" aria-label="How to add a cluster">
      <mat-button-toggle value="public"><mat-icon svgIcon="public" /> Join public</mat-button-toggle>
      <mat-button-toggle value="private"><mat-icon svgIcon="lock" /> Join private</mat-button-toggle>
      <mat-button-toggle value="create"><mat-icon svgIcon="add_circle" /> Create private</mat-button-toggle>
    </mat-button-toggle-group>

    @switch (mode) {
      @case ('public') {
        <p class="muted small">Public clusters are open to everyone who meets their rules.</p>
        <mat-form-field><mat-label>Public cluster</mat-label>
          <mat-select [(ngModel)]="publicName">
            @for (c of store.publicClusters(); track c.name) {
              <mat-option [value]="c.name">{{ label(c.name) }}</mat-option>
            }
          </mat-select>
          @if (selected(); as c) { <mat-hint>{{ rule(c.required_attestation_flags) }}. Created by {{ creator(c) }}.</mat-hint> }
        </mat-form-field>
        <mat-form-field><mat-label>Password (if required)</mat-label><input matInput type="password" [(ngModel)]="publicPassword" autocomplete="off" /></mat-form-field>
        <button mat-flat-button (click)="joinPublic()" [disabled]="busy() || !publicName">{{ busy() ? 'Joining…' : 'Join cluster' }}</button>
      }
      @case ('private') {
        <p class="muted small">Ask the cluster owner for its name and ID.</p>
        <mat-form-field><mat-label>Cluster name</mat-label><input matInput [(ngModel)]="privateName" placeholder="team-alpha" /></mat-form-field>
        <mat-form-field><mat-label>Cluster ID</mat-label><input matInput class="mono" [(ngModel)]="privateId" placeholder="xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx" /></mat-form-field>
        <mat-form-field><mat-label>Password (if required)</mat-label><input matInput type="password" [(ngModel)]="privatePassword" autocomplete="off" /></mat-form-field>
        <button mat-flat-button (click)="joinPrivate()" [disabled]="busy() || !privateName.trim() || !privateId.trim()">{{ busy() ? 'Joining…' : 'Join cluster' }}</button>
      }
      @case ('create') {
        <p class="muted small">A private cluster is visible only to peers you share its ID with.</p>
        <mat-form-field><mat-label>Cluster name</mat-label><input matInput [(ngModel)]="createName" placeholder="My team cluster" /></mat-form-field>
        <mat-form-field><mat-label>Password (optional)</mat-label><input matInput type="password" [(ngModel)]="createPassword" autocomplete="off" />
          <mat-hint>Setting a password enables end-to-end encryption inside the cluster.</mat-hint></mat-form-field>
        <app-attestation-rule [(flags)]="createFlags" />
        <button mat-flat-button (click)="create()" [disabled]="busy()">{{ busy() ? 'Creating…' : 'Create cluster' }}</button>
        @if (created()) {
          <div class="created">
            <div class="label">Cluster created: share this ID</div>
            <div class="row"><code class="break">{{ created() }}</code>
              <button mat-icon-button (click)="notify.copy(created(), 'Cluster ID copied')" aria-label="Copy cluster ID"><mat-icon svgIcon="content_copy" /></button></div>
          </div>
        }
      }
    }
    @if (error()) { <p class="error-text small">{{ error() }}</p> }
  `,
  styles: `
    :host { display: flex; flex-direction: column; gap: 12px; }
    .modes { align-self: flex-start; flex-wrap: wrap; }
    .modes mat-icon { width: 18px; height: 18px; margin-right: 4px; vertical-align: -4px; }
    p { margin: 0; }
    button[mat-flat-button] { align-self: flex-start; }
    .created { border: 1px solid var(--app-border); border-radius: 8px; padding: 10px 12px; background: rgba(52,211,153,.06); }
  `,
})
export class ClusterJoinForm {
  readonly store = inject(StatusStore);
  readonly notify = inject(Notify);
  readonly done = output<void>();
  mode: 'public' | 'private' | 'create' = 'public';
  publicName = this.store.publicClusters()[0]?.name || 'Public';
  publicPassword = '';
  privateName = '';
  privateId = '';
  privatePassword = '';
  createName = '';
  createPassword = '';
  readonly createFlags = signal(1);
  readonly busy = signal(false);
  readonly error = signal('');
  readonly created = signal('');
  label = displayClusterName;
  rule = attestationRule;
  creator = clusterCreator;
  selected = () => this.store.publicClusters().find((c) => c.name === this.publicName);

  private async exec(fn: () => Promise<unknown>, ok: string) {
    this.busy.set(true);
    this.error.set('');
    try {
      await fn();
      this.notify.ok(ok);
      this.done.emit();
    } catch (e) {
      this.error.set(errMsg(e));
    } finally {
      this.busy.set(false);
    }
  }

  joinPublic() {
    void this.exec(() => this.store.joinCluster({ name: this.publicName, password: this.publicPassword.trim() || undefined }), 'Joined ' + displayClusterName(this.publicName)).then(() => (this.publicPassword = ''));
  }
  joinPrivate() {
    void this.exec(() => this.store.joinCluster({ name: this.privateName.trim(), cluster_id: this.privateId.trim(), password: this.privatePassword.trim() || undefined }), 'Joined ' + this.privateName.trim())
      .then(() => { this.privateName = ''; this.privateId = ''; this.privatePassword = ''; });
  }
  create() {
    void this.exec(async () => {
      const id = await this.store.createCluster({ name: this.createName.trim() || null, password: this.createPassword.trim() || undefined, required_attestation_flags: this.createFlags() });
      this.created.set(id);
      this.createName = '';
      this.createPassword = '';
    }, 'Cluster created');
  }
}
