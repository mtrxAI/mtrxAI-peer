import { Component, inject, signal } from '@angular/core';
import { MatButtonModule } from '@angular/material/button';
import { MatCardModule } from '@angular/material/card';
import { MatDialog } from '@angular/material/dialog';
import { MatIconModule } from '@angular/material/icon';
import { MatSlideToggleModule } from '@angular/material/slide-toggle';
import { MatTooltipModule } from '@angular/material/tooltip';
import { errMsg, get, put } from '../../core/api';
import { Notify } from '../../core/notify';
import { EmptyState } from '../../shared/empty-state';
import { McpServer, McpServerDialog } from './mcp-server-dialog';

/** The MCP servers of this peer: Chat uses all enabled ones, agents those of their project. */
@Component({
  selector: 'app-mcp-servers',
  imports: [MatButtonModule, MatCardModule, MatIconModule, MatSlideToggleModule, MatTooltipModule, EmptyState],
  template: `
    <mat-card appearance="outlined" class="panel">
      <div class="panel-head"><h3>MCP servers</h3><span class="spacer"></span>
        <button mat-flat-button (click)="edit()" [disabled]="!servers()"><mat-icon svgIcon="add" /> Add server</button></div>
      <div class="panel-body">
        <p class="small muted intro">They give models new tools, such as your issue tracker or your notes. Chat uses every enabled server. Agents do too, unless their project names the ones to use.</p>
        @if (error()) { <div class="error-text">{{ error() }} <button mat-button (click)="load()">Retry</button></div> }
        @for (s of servers(); track s.name) {
          <div class="server" [class.off]="!s.enabled">
            <div class="who">
              <div class="name">{{ s.name }}</div>
              <div class="small muted mono where">{{ where(s) }}</div>
            </div>
            <mat-slide-toggle [checked]="!s.trusted" [disabled]="!s.enabled" (change)="change(s, { trusted: !$event.checked })" [aria-label]="'Ask before using ' + s.name">Ask me first</mat-slide-toggle>
            <mat-slide-toggle [checked]="s.enabled" (change)="change(s, { enabled: $event.checked })" [aria-label]="'Enable ' + s.name">Enabled</mat-slide-toggle>
            <div class="buttons">
              <button mat-icon-button (click)="edit(s)" matTooltip="Edit" [attr.aria-label]="'Edit ' + s.name"><mat-icon svgIcon="edit" /></button>
              <button mat-icon-button (click)="remove(s)" matTooltip="Remove" [attr.aria-label]="'Remove ' + s.name"><mat-icon svgIcon="delete" /></button>
            </div>
          </div>
        } @empty {
          @if (servers()) { <app-empty icon="extension" heading="No MCP servers yet" text="Add one by its web address, or as a program that runs on this device." /> }
        }
        @if (servers()?.length) {
          <p class="small muted">With "Ask me first" you approve every use, also in projects that run everything without asking. Without it, the model can do anything the server allows on its own, also in read-only projects.</p>
        }
      </div>
    </mat-card>
  `,
  styles: `
    .intro { margin: 0 0 8px; }
    .server { display: flex; align-items: center; flex-wrap: wrap; gap: 8px 20px; padding: 12px 0; border-top: 1px solid var(--app-border); }
    .who { flex: 1 1 220px; min-width: 0; }
    .name { font: var(--mat-sys-title-small); overflow-wrap: anywhere; }
    .where { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
    .mono { font-family: var(--mono); }
    .off .who { opacity: .6; }
    .buttons { display: flex; }
    @media (max-width: 600px) {
      .who { flex-basis: calc(100% - 120px); }
      .server mat-slide-toggle { order: 1; }
    }
  `,
})
export class McpServers {
  private notify = inject(Notify);
  private dialog = inject(MatDialog);
  readonly servers = signal<McpServer[] | null>(null);
  readonly error = signal('');

  constructor() { void this.load(); }

  where(s: McpServer) {
    if (s.transport === 'stdio') return [s.command, ...(s.args ?? [])].join(' ');
    // Without what may be a key.
    try { const u = new URL(s.url || ''); return u.origin + u.pathname + (u.search ? '?…' : ''); } catch { return s.url || ''; }
  }

  private async fetch() { return (await get<{ mcp_servers?: McpServer[] }>('/api/client/agent/config')).mcp_servers ?? []; }

  async load() {
    this.error.set('');
    try { this.servers.set(await this.fetch()); } catch (e) { this.error.set(errMsg(e)); }
  }

  /** Changes start from what the peer has now: agents can add servers too. */
  private async save(update: (list: McpServer[]) => McpServer[]) {
    const c = await put<{ mcp_servers?: McpServer[] }>('/api/client/agent/config', { mcp_servers: update(await this.fetch()) });
    this.servers.set(c.mcp_servers ?? []);
  }

  async change(s: McpServer, to: Partial<McpServer>) {
    const ok = await this.notify.run(() => this.save((l) => l.map((x) => (x.name === s.name ? { ...x, ...to } : x))), 'Saved');
    if (!ok) { this.servers.set([]); await this.load(); }
  }

  edit(s?: McpServer) {
    this.dialog.open(McpServerDialog, {
      width: '640px', maxWidth: '96vw', autoFocus: 'first-tabbable',
      data: {
        server: s, names: (this.servers() ?? []).map((x) => x.name).filter((n) => n !== s?.name),
        save: (n: McpServer) => this.save((l) => (s ? l.map((x) => (x.name === s.name ? n : x)) : [...l, n])),
      },
    });
  }

  async remove(s: McpServer) {
    if (!(await this.notify.confirm({ title: `Remove ${s.name}?`, message: 'Chat and agents can no longer use its tools.', confirm: 'Remove', danger: true }))) return;
    await this.notify.run(() => this.save((l) => l.filter((x) => x.name !== s.name)), 'Removed');
  }
}
