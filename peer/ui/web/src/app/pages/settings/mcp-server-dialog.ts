import { Component, ElementRef, inject, signal, viewChild } from '@angular/core';
import { FormsModule } from '@angular/forms';
import { MatButtonModule } from '@angular/material/button';
import { MatButtonToggleModule } from '@angular/material/button-toggle';
import { MAT_DIALOG_DATA, MatDialogModule, MatDialogRef } from '@angular/material/dialog';
import { MatFormFieldModule } from '@angular/material/form-field';
import { MatInputModule } from '@angular/material/input';
import { MatSlideToggleModule } from '@angular/material/slide-toggle';
import { errMsg, get, post } from '../../core/api';

export interface McpServer {
  name: string; enabled: boolean; transport: 'stdio' | 'http'; command?: string; args?: string[]; env?: Record<string, string>;
  url?: string; headers?: Record<string, string>; /** Runs without asking. */ trusted: boolean;
}

/** One line per argument in the form: spaces inside an argument need no quotes. */
const toLines = (l?: string[]) => (l ?? []).join('\n');
const fromLines = (t: string) => t.split('\n').map((x) => x.trim()).filter(Boolean);
const toPairs = (m: Record<string, string> | undefined, sep: string) => Object.entries(m ?? {}).map(([k, v]) => k + sep + v).join('\n');
function fromPairs(text: string, sep: string): Record<string, string> {
  const out: Record<string, string> = {};
  for (const l of fromLines(text)) {
    const i = l.indexOf(sep.trim());
    if (i < 1) throw new Error(`Write "${l}" as Name${sep}value`);
    out[l.slice(0, i).trim()] = l.slice(i + 1).trim();
  }
  return out;
}

/** The first server of a configuration as servers document it: `{"mcpServers": {"name": {…}}}`. */
export function parseConfig(text: string): Partial<McpServer> {
  let v: any = JSON.parse(text);
  v = v?.mcpServers ?? v?.servers ?? v;
  let name = v?.name;
  if (!v?.command && !v?.url && !v?.serverUrl) {
    const first = Object.entries<any>(v ?? {})[0];
    if (!first || typeof first[1] !== 'object') throw new Error('No server found in this text');
    [name, v] = first;
  }
  const url = v.url ?? v.serverUrl;
  if (!v.command && !url) throw new Error('The server has neither a command nor a url');
  return {
    name: name ?? '', transport: v.command ? 'stdio' : 'http', command: v.command, args: (v.args ?? []).map(String),
    env: v.env ?? {}, url, headers: v.headers ?? {},
  };
}

@Component({
  selector: 'app-mcp-server-dialog',
  imports: [FormsModule, MatButtonModule, MatButtonToggleModule, MatDialogModule, MatFormFieldModule, MatInputModule, MatSlideToggleModule],
  template: `
    <h2 mat-dialog-title>{{ data.server ? 'Edit ' + data.server.name : 'Add an MCP server' }}</h2>
    <mat-dialog-content class="stack">
      @if (!data.server) {
        <details><summary class="small">Paste its configuration instead</summary>
          <mat-form-field class="full"><mat-label>JSON from the server's instructions</mat-label>
            <textarea matInput rows="5" class="mono" [ngModel]="pasted()" (ngModelChange)="paste($event)" placeholder='{"mcpServers": {"notes": {"command": "npx", "args": ["-y", "notes-mcp"]}}}'></textarea></mat-form-field>
          @if (pasteError()) { <div class="small error-text">{{ pasteError() }}</div> }
        </details>
      }
      <mat-form-field><mat-label>Name</mat-label><input matInput [(ngModel)]="name" required [disabled]="!!data.server" placeholder="e.g. notes" />
        @if (data.server) { <mat-hint>Projects know it by this name</mat-hint> }</mat-form-field>
      @if (programs() || transport === 'stdio') {
        <mat-button-toggle-group hideSingleSelectionIndicator [(ngModel)]="transport" aria-label="Kind of server">
          <mat-button-toggle value="http">Web address</mat-button-toggle>
          <mat-button-toggle value="stdio">Program</mat-button-toggle>
        </mat-button-toggle-group>
      }
      @if (transport === 'http') {
        <mat-form-field><mat-label>Address</mat-label><input matInput class="mono" [(ngModel)]="url" required placeholder="https://example.com/mcp" /></mat-form-field>
        <mat-form-field><mat-label>Headers</mat-label>
          <textarea matInput rows="2" class="mono" [(ngModel)]="headers" placeholder="Authorization: Bearer …"></textarea>
          <mat-hint>Optional, one per line. Servers with a sign-in page (OAuth) do not work yet: use a token.</mat-hint></mat-form-field>
      } @else {
        <mat-form-field><mat-label>Program</mat-label><input matInput class="mono" [(ngModel)]="command" required placeholder="npx" /></mat-form-field>
        <mat-form-field><mat-label>Arguments</mat-label>
          <textarea matInput rows="3" class="mono" [(ngModel)]="args" placeholder="-y&#10;notes-mcp"></textarea><mat-hint>One per line</mat-hint></mat-form-field>
        <mat-form-field><mat-label>Variables</mat-label>
          <textarea matInput rows="2" class="mono" [(ngModel)]="env" placeholder="API_KEY=…"></textarea><mat-hint>Optional, one per line</mat-hint></mat-form-field>
        <div class="small muted">It runs in the same kind of sandbox as agents. With agents it sees the folders of their project, in Chat no folder of yours.</div>
      }
      <div class="setting">
        <div><div>Ask me first</div><div class="small muted">You approve every use of its tools, in Chat and in all projects.</div></div>
        <mat-slide-toggle [(ngModel)]="ask" aria-label="Ask me first" />
      </div>
      <div #result>
        @if (tools(); as t) {
          <div class="found"><div>It works. {{ t.length === 1 ? '1 tool' : t.length + ' tools' }}{{ t.length ? ':' : '' }}</div>
            @for (x of t; track x.name) { <div class="small" [title]="x.description"><span class="mono">{{ x.name }}</span>&nbsp; <span class="muted">{{ x.description }}</span></div> }</div>
        }
        @if (error()) { <div class="error-text small">{{ error() }}</div> }
      </div>
    </mat-dialog-content>
    <mat-dialog-actions>
      <button mat-stroked-button (click)="test()" [disabled]="!!busy() || !filled()">{{ busy() === 'test' ? 'Connecting…' : 'Test' }}</button>
      @if (busy() === 'test' && transport === 'stdio') { <span class="small muted">The first time can take some minutes</span> }
      <span class="spacer"></span>
      <button mat-button mat-dialog-close>Cancel</button>
      <button mat-flat-button (click)="save()" [disabled]="!!busy() || !filled()">{{ data.server ? 'Save' : 'Add' }}</button>
    </mat-dialog-actions>
  `,
  styles: `
    .stack { display: flex; flex-direction: column; gap: 14px; padding-top: 8px !important; }
    .stack > * { flex-shrink: 0; }
    mat-button-toggle-group { align-self: flex-start; }
    summary { cursor: pointer; color: var(--mat-sys-primary); padding-bottom: 8px; }
    .full { width: 100%; }
    .mono { font-family: var(--mono); }
    .setting { display: flex; align-items: center; justify-content: space-between; gap: 16px; }
    .spacer { flex: 1; }
    .found { padding: 10px 12px; border-radius: 8px; background: var(--mat-sys-surface-container-high); max-height: 150px; overflow: auto; }
    .found .small { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
    .error-text { overflow-wrap: anywhere; }
  `,
})
export class McpServerDialog {
  private ref = inject(MatDialogRef<McpServerDialog>);
  readonly data = inject<{ server?: McpServer; names: string[]; save: (s: McpServer) => Promise<void> }>(MAT_DIALOG_DATA);
  name = '';
  transport: 'stdio' | 'http' = 'http';
  url = '';
  headers = '';
  command = '';
  args = '';
  env = '';
  ask = !this.data.server?.trusted;
  private result = viewChild<ElementRef<HTMLElement>>('result');
  readonly pasted = signal('');
  readonly pasteError = signal('');
  readonly tools = signal<{ name: string; description: string }[] | null>(null);
  readonly error = signal('');
  readonly busy = signal<'' | 'test' | 'save'>('');
  /** Phones have nowhere to run them. */
  readonly programs = signal(true);

  constructor() {
    if (this.data.server) this.fill(this.data.server);
    void get<{ execution?: { container_supported?: boolean } }>('/api/client/agent/info')
      .then((i) => this.programs.set(i.execution?.container_supported !== false)).catch(() => {});
  }

  private fill(s: Partial<McpServer>) {
    this.name = s.name ?? '';
    this.transport = s.transport ?? 'http';
    this.url = s.url ?? '';
    this.headers = toPairs(s.headers, ': ');
    this.command = s.command ?? '';
    this.args = toLines(s.args);
    this.env = toPairs(s.env, '=');
  }

  paste(text: string) {
    this.pasted.set(text);
    this.pasteError.set('');
    if (!text.trim()) return;
    try { this.fill(parseConfig(text)); } catch (e) { this.pasteError.set(errMsg(e)); }
  }

  filled() { return !!this.name.trim() && !!(this.transport === 'http' ? this.url : this.command).trim(); }

  private value(): McpServer {
    const name = this.name.trim();
    if (this.data.names.includes(name)) throw new Error(`There is already a server named "${name}"`);
    const base = { name, enabled: this.data.server?.enabled ?? true, trusted: !this.ask, transport: this.transport };
    return this.transport === 'http'
      ? { ...base, url: this.url.trim(), headers: fromPairs(this.headers, ': ') }
      : { ...base, command: this.command.trim(), args: fromLines(this.args), env: fromPairs(this.env, '=') };
  }

  private async run(what: 'test' | 'save', action: (s: McpServer) => Promise<void>) {
    this.busy.set(what);
    this.error.set('');
    this.tools.set(null);
    try { await action(this.value()); } catch (e) { this.error.set(errMsg(e)); }
    this.busy.set('');
    // Below the form, so often out of sight.
    setTimeout(() => this.result()?.nativeElement.scrollIntoView({ block: 'nearest' }));
  }

  test() { return this.run('test', async (s) => this.tools.set((await post<{ tools: { name: string; description: string }[] }>('/api/client/agent/mcp/test', s)).tools)); }
  save() { return this.run('save', async (s) => { await this.data.save(s); this.ref.close(); }); }
}
