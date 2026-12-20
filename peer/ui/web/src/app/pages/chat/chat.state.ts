import { Injectable, computed, signal } from '@angular/core';
import { del, enc, errorText, get, post, put } from '../../core/api';
import { ChatMessage, ChatModel, ChatSession, ChatSessionSummary } from '../../core/types';

/** Chat state lives at app level so a reply keeps streaming while you look at other pages. */
@Injectable({ providedIn: 'root' })
export class ChatState {
  readonly models = signal<ChatModel[]>([]);
  readonly model = signal(localStorage.getItem('mtrxai_chat_model') || '');
  readonly sessions = signal<ChatSessionSummary[]>([]);
  readonly sessionId = signal<string | null>(null);
  readonly title = signal('New chat');
  readonly messages = signal<ChatMessage[]>([]);
  readonly streaming = signal(false);
  readonly error = signal('');
  readonly loadingModels = signal(false);
  readonly loaded = signal(false);
  private abort: AbortController | null = null;

  readonly selectedModel = computed(() => this.models().find((m) => m.name === this.model()) ?? null);

  async init(compact: boolean) {
    await Promise.all([this.loadModels(), this.loadSessions()]);
    if (!this.loaded()) {
      this.loaded.set(true);
      if (!compact && !this.sessionId()) {
        const first = this.sessions()[0];
        if (first) await this.open(first.id);
      }
    }
  }

  async loadModels() {
    this.loadingModels.set(true);
    try {
      const d = await get<{ models: ChatModel[] }>('/api/client/chat/models');
      this.models.set(d.models ?? []);
      if (!this.model() || !this.models().some((m) => m.name === this.model())) {
        if (!this.model() && this.models().length) this.setModel(this.models()[0].name, false);
      }
    } catch (e) {
      this.error.set(String((e as Error).message || e));
    } finally {
      this.loadingModels.set(false);
    }
  }

  async loadSessions() {
    try {
      const d = await get<{ sessions: ChatSessionSummary[] }>('/api/client/chat/sessions');
      this.sessions.set(d.sessions ?? []);
    } catch (e) {
      this.error.set(String((e as Error).message || e));
    }
  }

  async setModel(name: string, persist = true) {
    this.model.set(name);
    localStorage.setItem('mtrxai_chat_model', name);
    if (persist && this.sessionId()) await this.persist();
  }

  async create() {
    this.stop();
    this.error.set('');
    const s = await post<ChatSession>('/api/client/chat/sessions', { model: this.model() || undefined, title: 'New chat' });
    this.apply(s);
    await this.loadSessions();
  }

  async open(id: string) {
    if (id === this.sessionId()) return;
    this.stop();
    this.error.set('');
    const s = await get<ChatSession>('/api/client/chat/sessions/' + enc(id));
    this.apply(s);
  }

  private apply(s: ChatSession) {
    this.sessionId.set(s.id);
    this.title.set(s.title || 'New chat');
    this.messages.set(s.messages ?? []);
    if (s.model) this.model.set(s.model);
  }

  close() {
    this.sessionId.set(null);
    this.messages.set([]);
    this.title.set('New chat');
  }

  async remove(id: string) {
    if (this.sessionId() === id) this.stop();
    await del('/api/client/chat/sessions/' + enc(id));
    this.sessions.update((l) => l.filter((s) => s.id !== id));
    if (this.sessionId() === id) this.close();
  }

  async clear() {
    this.stop();
    this.messages.set([]);
    this.error.set('');
    this.title.set('New chat');
    await this.persist();
  }

  async persist() {
    const id = this.sessionId();
    if (!id) return;
    try {
      const s = await put<ChatSession>('/api/client/chat/sessions/' + enc(id), {
        title: this.title() || 'New chat', model: this.model() || '',
        messages: this.messages().map((m) => ({ role: m.role, content: m.content || '' })),
      });
      this.title.set(s.title || this.title());
      await this.loadSessions();
    } catch (e) {
      this.error.set(String((e as Error).message || e));
    }
  }

  stop() {
    try { this.abort?.abort(); } catch { /* ignore */ }
    this.abort = null;
    this.streaming.set(false);
  }

  /** Streams Ollama-style NDJSON from /api/client/chat (same contract as the previous UI). */
  async send(text: string, onDelta?: () => void) {
    text = text.trim();
    if (!text || this.streaming()) return;
    if (!this.sessionId()) await this.create();
    if (!this.model()) { this.error.set('Pick a model first.'); return; }
    this.error.set('');
    const history = [...this.messages(), { role: 'user', content: text }];
    this.messages.set([...history, { role: 'assistant', content: '' }]);
    const abort = new AbortController();
    this.abort = abort;
    this.streaming.set(true);
    const append = (delta: string) => {
      this.messages.update((list) => {
        const copy = list.slice();
        const last = copy[copy.length - 1];
        copy[copy.length - 1] = { ...last, content: (last.content || '') + delta };
        return copy;
      });
      onDelta?.();
    };
    try {
      const r = await fetch('/api/client/chat', {
        method: 'POST', headers: { 'Content-Type': 'application/json' }, signal: abort.signal,
        body: JSON.stringify({ model: this.model(), messages: history, stream: true }),
      });
      if (!r.ok) throw new Error(errorText(await r.text(), 'Chat failed (' + r.status + ')'));
      const reader = r.body?.getReader();
      if (!reader) {
        const data = await r.json();
        append(data?.message?.content ?? data?.response ?? '');
        return;
      }
      const decoder = new TextDecoder();
      let buffer = '';
      const handle = (line: string) => {
        const t = line.trim();
        if (!t) return;
        let chunk: any;
        try { chunk = JSON.parse(t); } catch { return; }
        if (chunk?.error) throw new Error(typeof chunk.error === 'string' ? chunk.error : JSON.stringify(chunk.error));
        const delta = chunk?.message?.content;
        if (typeof delta === 'string' && delta) append(delta);
      };
      for (;;) {
        const { done, value } = await reader.read();
        if (done) break;
        buffer += decoder.decode(value, { stream: true });
        const lines = buffer.split('\n');
        buffer = lines.pop() ?? '';
        lines.forEach(handle);
      }
      handle(buffer);
    } catch (e) {
      if ((e as Error)?.name !== 'AbortError') {
        this.error.set(String((e as Error)?.message || e));
        const list = this.messages();
        if (list.length && list[list.length - 1].role === 'assistant' && !list[list.length - 1].content) this.messages.set(list.slice(0, -1));
      }
    } finally {
      this.streaming.set(false);
      this.abort = null;
      await this.persist();
    }
  }
}
