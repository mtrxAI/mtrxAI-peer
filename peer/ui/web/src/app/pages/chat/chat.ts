import { Component, ElementRef, OnDestroy, OnInit, computed, effect, inject, signal, viewChild } from '@angular/core';
import { FormsModule } from '@angular/forms';
import { toSignal } from '@angular/core/rxjs-interop';
import { map } from 'rxjs';
import { BreakpointObserver } from '@angular/cdk/layout';
import { MatButtonModule } from '@angular/material/button';
import { MatIconModule } from '@angular/material/icon';
import { MatTooltipModule } from '@angular/material/tooltip';
import { MatProgressBarModule } from '@angular/material/progress-bar';
import { ChatState } from './chat.state';
import { ModelPicker } from './model-picker';
import { MarkdownPipe } from '../../shared/markdown';
import { AttachButton, FileChips, FileDrop } from '../../shared/attachments';
import { StopButton } from '../../shared/stop-button';
import { readForChat } from '../../core/files';
import { VoiceRecorder } from '../../core/voice';
import { EmptyState } from '../../shared/empty-state';
import { ChatMessage, ChatToolUse } from '../../core/types';
import { StatusStore } from '../../core/status.store';
import { Notify } from '../../core/notify';
import { formatRelative } from '../../core/format';

@Component({
  selector: 'app-chat',
  imports: [FormsModule, MatButtonModule, MatIconModule, MatTooltipModule, MatProgressBarModule, ModelPicker, MarkdownPipe, EmptyState, AttachButton, StopButton, FileChips, FileDrop],
  templateUrl: './chat.html',
  styleUrl: './chat.scss',
})
export class ChatPage implements OnInit, OnDestroy {
  readonly chat = inject(ChatState);
  private store = inject(StatusStore);
  private notify = inject(Notify);
  private bp = inject(BreakpointObserver);
  readonly compact = toSignal(this.bp.observe('(max-width: 820px)').pipe(map((r) => r.matches || this.store.mobile)), { initialValue: this.store.mobile });
  readonly scroller = viewChild<ElementRef<HTMLElement>>('scroller');
  readonly input = signal('');
  readonly reading = signal(false);
  readonly voice = new VoiceRecorder();
  private stick = true;
  rel = formatRelative;

  readonly showList = computed(() => !this.compact() || !this.chat.sessionId());
  readonly showThread = computed(() => !this.compact() || !!this.chat.sessionId());
  readonly suggestions = ['Explain how clusters and swarms differ', 'Write a Python function that retries an HTTP call', 'Summarize this text for me:'];

  constructor() {
    effect(() => {
      this.chat.sessionId();
      queueMicrotask(() => this.scrollBottom(true));
    });
  }

  ngOnInit() {
    void this.chat.init(this.compact());
  }

  ngOnDestroy() { this.voice.cancel(); }

  /** Speech becomes text in the message box, to check before sending. */
  dictate() {
    void this.voice.toggle((text) => this.input.update((v) => (v.trim() ? v.trimEnd() + ' ' + text : text)));
  }

  async newChat() {
    await this.notify.run(() => this.chat.create());
  }

  async open(id: string) {
    await this.notify.run(() => this.chat.open(id));
  }

  async remove(id: string, ev: Event) {
    ev.stopPropagation();
    if (!(await this.notify.confirm({ title: 'Delete this chat?', confirm: 'Delete', danger: true }))) return;
    await this.notify.run(() => this.chat.remove(id));
  }

  async send(text?: string) {
    const t = (text ?? this.input()).trim();
    if ((!t && !this.chat.files().length) || this.chat.streaming() || !this.chat.model() || this.reading() || this.chat.filesProblem()) return;
    this.input.set('');
    this.stick = true;
    await this.chat.send(t, () => this.scrollBottom());
  }

  async attach(files: File[]) {
    this.reading.set(true);
    for (const f of files) {
      try {
        const a = await readForChat(f);
        this.chat.files.update((l) => [...l, a]);
      } catch (e) { this.notify.error(e); }
    }
    this.reading.set(false);
  }

  detach(i: number) { this.chat.files.update((l) => l.filter((_, n) => n !== i)); }

  onKey(ev: KeyboardEvent) {
    if (ev.key === 'Enter' && !ev.shiftKey && !ev.isComposing && !this.store.mobile) {
      ev.preventDefault();
      void this.send();
    }
  }

  onScroll() {
    const el = this.scroller()?.nativeElement;
    if (el) this.stick = el.scrollHeight - el.scrollTop - el.clientHeight < 80;
  }

  scrollBottom(force = false) {
    const el = this.scroller()?.nativeElement;
    if (!el || (!force && !this.stick)) return;
    requestAnimationFrame(() => (el.scrollTop = el.scrollHeight));
  }

  json(v: unknown) { return JSON.stringify(v, null, 2); }
  hasArgs(t: ChatToolUse) { return !!t.arguments && Object.keys(t.arguments as object).length > 0; }
  /** The reply waits for the user, not for the model. */
  waiting(m: ChatMessage) { return !!m.tools?.some((t) => t.approval); }
  toolLine(t: ChatToolUse) {
    const what = t.server + ' · ' + t.tool;
    return t.declined ? 'Declined: ' + what : t.error ? 'Failed: ' + what : t.output === undefined ? 'Running ' + what : 'Used ' + what;
  }
  approve(t: ChatToolUse, ok: boolean, always = false) {
    void this.notify.run(() => this.chat.approve(t, ok, always));
  }

  copy(text: string) {
    void this.notify.copy(text, 'Message copied');
  }
}
