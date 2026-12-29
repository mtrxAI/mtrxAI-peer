import { Component, Directive, booleanAttribute, input, output } from '@angular/core';
import { MatButtonModule } from '@angular/material/button';
import { MatIconModule } from '@angular/material/icon';
import { MatTooltipModule } from '@angular/material/tooltip';
import { formatBytes } from '../core/format';

/** Paperclip that opens the system's file picker. */
@Component({
  selector: 'app-attach-button',
  imports: [MatButtonModule, MatIconModule, MatTooltipModule],
  template: `
    <button mat-icon-button type="button" (click)="picker.click()" [disabled]="disabled()" matTooltip="Attach files" aria-label="Attach files"><mat-icon svgIcon="attach_file" /></button>
    <input #picker type="file" multiple hidden (change)="picked(picker)" />`,
})
export class AttachButton {
  readonly disabled = input(false);
  readonly files = output<File[]>();
  picked(el: HTMLInputElement) {
    const files = Array.from(el.files ?? []);
    el.value = ''; // the same file can be picked again
    if (files.length) this.files.emit(files);
  }
}

/** Takes files dropped on the element or pasted into it. */
@Directive({
  selector: '[appFileDrop]',
  host: {
    '[class.dropping]': 'over', '(dragover)': 'drag($event)', '(dragleave)': 'leave($event)', '(drop)': 'drop($event)', '(paste)': 'paste($event)',
  },
})
export class FileDrop {
  readonly dropDisabled = input(false);
  readonly appFileDrop = output<File[]>();
  over = false;

  drag(ev: DragEvent) {
    if (this.dropDisabled() || !ev.dataTransfer?.types.includes('Files')) return;
    ev.preventDefault();
    this.over = true;
  }
  leave(ev: DragEvent) {
    if (!(ev.currentTarget as Element).contains(ev.relatedTarget as Node | null)) this.over = false;
  }
  drop(ev: DragEvent) {
    this.over = false;
    if (this.dropDisabled() || !ev.dataTransfer?.files.length) return;
    ev.preventDefault();
    this.appFileDrop.emit(Array.from(ev.dataTransfer.files));
  }
  paste(ev: ClipboardEvent) {
    // Office apps put a picture next to copied text: the text is what is wanted then.
    const d = ev.clipboardData;
    if (this.dropDisabled() || !d?.files.length || d.getData('text/plain')) return;
    ev.preventDefault();
    this.appFileDrop.emit(Array.from(d.files));
  }
}

export interface Chip { name: string; size?: number; image?: string; text?: string; }

/** Attached files, as small cards. */
@Component({
  selector: 'app-file-chips',
  imports: [MatIconModule],
  template: `
    @for (f of files(); track $index) {
      <span class="chip" [title]="f.name">
        @if (f.image) { <img [src]="f.image" alt="" /> } @else { <mat-icon svgIcon="description" /> }
        <span class="txt"><span class="n">{{ f.name }}</span>@if (f.size) { <span class="s">{{ info(f) }}</span> }</span>
        @if (removable()) { <button type="button" (click)="remove.emit($index)" [attr.aria-label]="'Remove ' + f.name"><mat-icon svgIcon="close" /></button> }
      </span>
    }`,
  styles: `
    :host { display: flex; flex-wrap: wrap; gap: 6px; }
    :host:empty { display: none; }
    .chip { display: inline-flex; align-items: center; gap: 8px; max-width: min(260px, 100%); box-sizing: border-box; padding: 5px 8px 5px 6px; border-radius: 10px;
      background: var(--mat-sys-surface-container-high); border: 1px solid var(--app-border); color: var(--mat-sys-on-surface); }
    img { width: 34px; height: 34px; object-fit: cover; border-radius: 6px; flex: none; }
    mat-icon { flex: none; width: 20px; height: 20px; color: var(--app-muted); }
    .txt { display: flex; flex-direction: column; min-width: 0; text-align: left; }
    .n { font: var(--mat-sys-label-large); overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
    .s { font: var(--mat-sys-label-small); color: var(--app-muted); }
    button { display: grid; place-items: center; width: 28px; height: 28px; margin-right: -4px; border: 0; border-radius: 50%; background: none; color: inherit; cursor: pointer; flex: none; }
    button:hover, button:focus-visible { background: rgba(255,255,255,.08); }
  `,
})
export class FileChips {
  readonly files = input<Chip[]>([]);
  readonly removable = input(false, { transform: booleanAttribute });
  readonly remove = output<number>();
  /** Size, and for text about how much of the model's memory it takes. */
  info(f: Chip) {
    const tokens = f.text ? Math.ceil(f.text.length / 4) : 0;
    return formatBytes(f.size!) + (tokens >= 1000 ? ` · ~${Math.round(tokens / 1000)}k tokens` : '');
  }
}
