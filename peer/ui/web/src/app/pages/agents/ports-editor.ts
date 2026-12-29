import { Component, inject, input, signal } from '@angular/core';
import { FormsModule } from '@angular/forms';
import { MAT_DIALOG_DATA, MatDialogModule, MatDialogRef } from '@angular/material/dialog';
import { MatFormFieldModule } from '@angular/material/form-field';
import { MatInputModule } from '@angular/material/input';
import { MatSelectModule } from '@angular/material/select';
import { MatButtonModule } from '@angular/material/button';
import { MatIconModule } from '@angular/material/icon';
import { MatTooltipModule } from '@angular/material/tooltip';
import { AgentsState, SessionMeta } from './agents.state';
import { errMsg } from '../../core/api';

/** A port being edited. `outside` is the one on the computer, empty when it is the same. */
export interface PortRow { inside: number | null; outside: number | null; protocol: string; }

/** From the peer's form: `8080:3000/tcp` (computer:sandbox). */
export function parsePort(s: string): PortRow {
  const [ports, protocol] = s.split('/');
  const [outside, inside] = ports.split(':').map(Number);
  return { inside: inside ?? outside, outside: inside === undefined || inside === outside ? null : outside, protocol: protocol || 'tcp' };
}

/** What the peer takes. On the computer itself there is only one number. */
export function portList(rows: PortRow[] | undefined, host: boolean): string[] {
  return (rows ?? []).filter((r) => r.inside || (host && r.outside)).map((r) => {
    const outside = r.outside || r.inside;
    return `${outside}:${host ? outside : r.inside}/${r.protocol}`;
  });
}

/** Ports of this computer that lead to programs the agent starts. */
@Component({
  selector: 'app-ports-editor',
  imports: [FormsModule, MatFormFieldModule, MatInputModule, MatSelectModule, MatButtonModule, MatIconModule, MatTooltipModule],
  template: `
    <div class="row between"><span class="label">Open ports</span>
      @if (!blocked()) { <button mat-button (click)="ports().push({ inside: null, outside: null, protocol: 'tcp' })"><mat-icon svgIcon="add" /> Add port</button> }</div>
    @if (blocked()) {
      <p class="small muted">Agents protected by {{ state.info()?.execution?.host_protection?.name }} cannot open ports. Run the session in a container to use a web server or another service it starts.</p>
    } @else {
      <p class="small muted">{{ host() ? 'The agent uses these ports for the servers it starts, such as a web page to try.' : 'Lets you open what the agent starts in the container, such as a web page to try. Only this computer can connect.' }}</p>
      @for (p of ports(); track $index; let i = $index) {
        <div class="port" [class.one]="host()">
          @if (host()) {
            <mat-form-field><mat-label>Port</mat-label><input matInput type="number" min="1" max="65535" [ngModel]="p.outside || p.inside" (ngModelChange)="p.inside = $event; p.outside = null" placeholder="3000" /></mat-form-field>
          } @else {
            <mat-form-field><mat-label>Port in the container</mat-label><input matInput type="number" min="1" max="65535" [(ngModel)]="p.inside" placeholder="3000" /></mat-form-field>
            <mat-form-field><mat-label>Port on the computer</mat-label><input matInput type="number" min="1" max="65535" [(ngModel)]="p.outside" [placeholder]="p.inside ? '' + p.inside : 'the same'" /></mat-form-field>
          }
          <mat-form-field class="proto"><mat-label>Protocol</mat-label>
            <mat-select [(ngModel)]="p.protocol"><mat-option value="tcp">TCP</mat-option><mat-option value="udp">UDP</mat-option></mat-select></mat-form-field>
          <button mat-icon-button (click)="ports().splice(i, 1)" matTooltip="Remove" aria-label="Remove port"><mat-icon svgIcon="close" /></button>
        </div>
      }
    }
  `,
  styles: `
    :host { display: flex; flex-direction: column; gap: 6px; }
    .port { display: grid; grid-template-columns: 1fr 1fr 110px auto; gap: 6px; align-items: center; }
    .port.one { grid-template-columns: 1fr 110px auto; }
    p { margin: 0; }
    @media (max-width: 720px) {
      .port:not(.one) { grid-template-columns: 1fr 1fr auto; }
      .port:not(.one) .proto { grid-column: 1 / 3; grid-row: 2; }
    }
  `,
})
export class PortsEditor {
  readonly state = inject(AgentsState);
  readonly ports = input.required<PortRow[]>();
  /** The session runs directly on the computer. */
  readonly host = input(false);
  readonly unprotected = input(false);
  /** The system lets nobody connect to a protected agent. */
  blocked() { return this.host() && !this.unprotected() && this.state.info()?.execution?.host_protection?.listen === false; }
}

/** Change the ports of a session. */
@Component({
  selector: 'app-ports-dialog',
  imports: [MatDialogModule, MatButtonModule, PortsEditor],
  template: `
    <h2 mat-dialog-title>{{ shared ? 'Ports of this project' : 'Ports of this session' }}</h2>
    <mat-dialog-content class="stack">
      <app-ports-editor [ports]="ports" [host]="host" [unprotected]="!!session.unprotected" />
      @if (!host) { <p class="small muted">{{ shared ? 'All sessions of the project share its container. ' : '' }}Saving restarts the container: programs running in it stop, its files are kept.</p> }
      @if (error()) { <p class="error-text">{{ error() }}</p> }
    </mat-dialog-content>
    <mat-dialog-actions align="end">
      <button mat-button mat-dialog-close>Cancel</button>
      <button mat-flat-button (click)="save()" [disabled]="busy()">{{ busy() ? 'Saving…' : 'Save' }}</button>
    </mat-dialog-actions>
  `,
})
export class PortsDialog {
  private state = inject(AgentsState);
  private ref = inject(MatDialogRef<PortsDialog>);
  readonly session = inject<SessionMeta>(MAT_DIALOG_DATA);
  readonly host = this.session.execution === 'host';
  readonly shared = !this.host && !!this.session.project;
  readonly ports = (this.session.ports ?? []).map(parsePort);
  readonly busy = signal(false);
  readonly error = signal('');

  async save() {
    this.busy.set(true);
    this.error.set('');
    try {
      await this.state.setPorts(this.session.id, portList(this.ports, this.host));
      this.ref.close(true);
    } catch (e) {
      this.error.set(errMsg(e));
    } finally {
      this.busy.set(false);
    }
  }
}
