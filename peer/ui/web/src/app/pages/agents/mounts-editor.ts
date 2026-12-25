import { Component, inject, input, signal } from '@angular/core';
import { FormsModule } from '@angular/forms';
import { MatFormFieldModule } from '@angular/material/form-field';
import { MatInputModule } from '@angular/material/input';
import { MatSelectModule } from '@angular/material/select';
import { MatButtonModule } from '@angular/material/button';
import { MatIconModule } from '@angular/material/icon';
import { MatTooltipModule } from '@angular/material/tooltip';
import { AgentsState, Mount, blankMount } from './agents.state';
import { errMsg } from '../../core/api';

/** Host folder → container path mounts, with a folder browser limited to the allowed roots. */
@Component({
  selector: 'app-mounts-editor',
  imports: [FormsModule, MatFormFieldModule, MatInputModule, MatSelectModule, MatButtonModule, MatIconModule, MatTooltipModule],
  template: `
    <div class="row between"><span class="label">Folders the agent can see</span>
      <button mat-button (click)="mounts().push(blank(mounts().length))"><mat-icon svgIcon="add" /> Add folder</button></div>
    @if (state.onDevice()) { <p class="small muted">Folders are kept in the app's own storage on this phone. New ones are created for you.</p> }
    @else if (roots().length) { <p class="small muted">Allowed roots: {{ roots().join(', ') }}</p> }
    @else if (state.isRemote()) { <p class="small warn">The remote peer has no allowed mount roots: set them in its Settings → Agents to mount folders from here.</p> }
    @for (m of mounts(); track $index; let i = $index) {
      <div class="mount" [class.device]="state.onDevice()">
        @if (state.onDevice()) {
          <mat-form-field><mat-label>Folder name</mat-label><input matInput [ngModel]="state.folderLabel(m.host)" (ngModelChange)="m.host = state.deviceFolder($event)" [ngModelOptions]="{ updateOn: 'blur' }" [placeholder]="placeholder()" /></mat-form-field>
        } @else {
          <mat-form-field><mat-label>Host folder</mat-label><input matInput class="mono" [(ngModel)]="m.host" placeholder="/home/me/projects/app" /></mat-form-field>
        }
        @if (roots().length) { <button mat-icon-button (click)="open(i, m.host || null)" matTooltip="Browse"><mat-icon svgIcon="folder_open" /></button> }
        @if (!state.onDevice()) { <mat-form-field><mat-label>Path inside</mat-label><input matInput class="mono" [(ngModel)]="m.container" /></mat-form-field> }
        <mat-form-field class="mode"><mat-label>Access</mat-label>
          <mat-select [(ngModel)]="m.mode"><mat-option value="rw">Read-write</mat-option><mat-option value="ro">Read-only</mat-option></mat-select></mat-form-field>
        <button mat-icon-button (click)="mounts().splice(i, 1)" matTooltip="Remove"><mat-icon svgIcon="close" /></button>
      </div>
    }
    @if (browsing()) {
      <div class="browser">
        <div class="row">
          <button mat-icon-button (click)="up()" [disabled]="!path()" matTooltip="Up"><mat-icon svgIcon="arrow_upward" /></button>
          <span class="mono small ellipsis grow">{{ path() ? state.folderLabel(path()!) : state.onDevice() ? 'Agent folders' : 'Allowed roots' }}</span>
          @if (path()) { <button mat-flat-button (click)="pick()">Use this folder</button> }
          <button mat-icon-button (click)="browsing.set(false)" matTooltip="Close"><mat-icon svgIcon="close" /></button>
        </div>
        @if (berr()) { <p class="error-text small">{{ berr() }}</p> }
        <div class="dirs">
          @for (d of dirs(); track d) { <button mat-stroked-button (click)="open(idx, d)"><mat-icon svgIcon="folder" /> {{ state.onDevice() ? state.folderLabel(d) : base(d) }}</button> }
          @empty { <span class="small muted">No sub-folders.</span> }
        </div>
      </div>
    }
  `,
  styles: `
    :host { display: flex; flex-direction: column; gap: 6px; }
    .mount { display: grid; grid-template-columns: 1fr auto 1fr 150px auto; gap: 6px; align-items: center; }
    .mount:not(:has(button[mattooltip="Browse"])) { grid-template-columns: 1fr 1fr 150px auto; }
    .browser { border: 1px solid var(--app-border); border-radius: 10px; padding: 8px; display: flex; flex-direction: column; gap: 8px; }
    .grow { flex: 1; }
    .dirs { display: flex; flex-wrap: wrap; gap: 6px; max-height: 200px; overflow: auto; }
    .warn { color: var(--app-warn); }
    p { margin: 0; }
    @media (max-width: 720px) { .mount, .mount:not(:has(button[mattooltip="Browse"])) { grid-template-columns: 1fr; } }
    .mount.device { grid-template-columns: 1fr auto auto; }
    .mount.device .mode { grid-column: 1 / -1; grid-row: 2; }
  `,
})
export class MountsEditor {
  readonly state = inject(AgentsState);
  readonly mounts = input.required<Mount[]>();
  readonly placeholder = input('my-project');
  readonly roots = () => this.state.info()?.allowed_mount_roots ?? [];
  readonly browsing = signal(false);
  readonly path = signal<string | null>(null);
  readonly dirs = signal<string[]>([]);
  readonly berr = signal('');
  private rootList: string[] = [];
  idx = 0;
  blank = blankMount;
  base = (p: string) => (p || '').split(/[\\/]/).filter(Boolean).pop() || p;

  async open(i: number, p: string | null) {
    this.browsing.set(true);
    this.idx = i;
    this.berr.set('');
    try {
      const d = await this.state.browse(p);
      this.path.set(d.path);
      this.dirs.set(d.dirs ?? []);
      this.rootList = d.roots ?? [];
    } catch (e) {
      this.berr.set(errMsg(e));
    }
  }
  up() {
    const p = this.path();
    if (!p) return;
    if (this.rootList.includes(p)) { void this.open(this.idx, null); return; }
    void this.open(this.idx, p.replace(/[\\/][^\\/]+$/, '') || null);
  }
  pick() {
    this.mounts()[this.idx].host = this.path() || '';
    this.browsing.set(false);
  }
}
