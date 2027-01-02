import { Injectable, computed, signal } from '@angular/core';
import { del, enc, errorText, get, post, put } from '../../core/api';
import { ChatAttachment, shrinkImage } from '../../core/files';
import { ChatMessage, ChatSearch, ChatToolUse, ChatModel, ChatSession, ChatSessionSummary } from '../../core/types';

/** Members of a swarm take requests of up to 512 KB; pictures get this much of it (as base64). */
const NETWORK_IMAGE_CHARS = 340_000;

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
  /** The chosen model cannot use tools, so the last reply was written without internet search. */
  readonly noSearch = signal(false);
  /** The same for the tools of MCP servers. */
  readonly noTools = signal(false);
  /** MCP servers that could not be used for the last reply. */
  readonly toolProblems = signal<{ server: string; error: string }[]>([]);
  /** Files of the message being written. */
  readonly files = signal<ChatAttachment[]>([]);
  private abort: AbortController | null = null;

  readonly selectedModel = computed(() => this.models().find((m) => m.name === this.model()) ?? null);
  /** Why the attached files cannot go to the chosen model. */
  readonly filesProblem = computed(() => {
    const m = this.selectedModel();
    return m?.vision === false && this.files().some((f) => f.image) ? `${m.name} cannot see images. Choose a model marked "vision" or remove the image.` : '';
  });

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
    this.resetNotes();
    this.sessionId.set(s.id);
    this.title.set(s.title || 'New chat');
    this.messages.set(s.messages ?? []);
    if (s.model) this.model.set(s.model);
  }

  private resetNotes() {
    this.noSearch.set(false);
    this.noTools.set(false);
    this.toolProblems.set([]);
  }

  /** Answer a tool that waits for approval; `always` covers its server until the reply ends. */
  async approve(t: ChatToolUse, approve: boolean, always = false) {
    await post('/api/client/chat/approvals/' + enc(t.approval!), { approve, always });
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
        messages: this.messages().map((m) => ({ role: m.role, content: m.content || '', attachments: m.attachments?.length ? m.attachments : undefined, searches: m.searches?.length ? m.searches : undefined, tools: m.tools?.length ? m.tools.map((t) => ({ ...t, approval: undefined })) : undefined })),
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

  /** Messages as the model gets them: text of the files before the question, pictures beside it. */
  private async wire(list: ChatMessage[]) {
    const m = this.selectedModel();
    const network = ['cluster', 'swarm', 'network'].includes(m?.source_kind ?? '');
    let room = network ? NETWORK_IMAGE_CHARS : Infinity;
    const out: { role: string; content: string; images?: string[] }[] = [];
    for (const msg of list.slice().reverse()) {
      const images: string[] = [];
      const parts: string[] = [];
      const pictures = (msg.attachments ?? []).filter((a) => a.image).length;
      const share = room / Math.max(1, pictures);
      for (const a of msg.attachments ?? []) {
        if (a.text) parts.push(`<file name="${a.name.replace(/"/g, "'")}">\n${a.text}\n</file>`);
        if (!a.image) continue;
        let url: string | null = m?.vision === false ? null : a.image;
        if (url && url.length > share) url = share < 40_000 ? null : await shrinkImage(await (await fetch(url)).blob(), a.name, share);
        if (url) { room -= url.length; images.push(url.slice(url.indexOf(',') + 1)); }
        else parts.push(`[The image ${a.name} is not included here]`);
      }
      if (msg.content) parts.push(msg.content);
      out.unshift({ role: msg.role, content: parts.join('\n\n'), ...(images.length ? { images } : {}) });
    }
    return out;
  }

  /** Streams Ollama-style NDJSON from /api/client/chat (same contract as the previous UI). */
  async send(text: string, onDelta?: () => void) {
    text = text.trim();
    const attachments = this.files();
    if ((!text && !attachments.length) || this.streaming() || this.filesProblem()) return;
    if (!this.sessionId()) await this.create();
    if (!this.model()) { this.error.set('Pick a model first.'); return; }
    this.error.set('');
    this.files.set([]);
    this.resetNotes();
    const history: ChatMessage[] = [...this.messages(), { role: 'user', content: text, ...(attachments.length ? { attachments } : {}) }];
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
    const searches: ChatSearch[] = [];
    const showSearches = () => {
      this.messages.update((list) => [...list.slice(0, -1), { ...list[list.length - 1], searches: searches.slice() }]);
      onDelta?.();
    };
    const tools: ChatToolUse[] = [];
    const showTools = () => {
      this.messages.update((list) => [...list.slice(0, -1), { ...list[list.length - 1], tools: tools.slice() }]);
      onDelta?.();
    };
    try {
      const r = await fetch('/api/client/chat', {
        method: 'POST', headers: { 'Content-Type': 'application/json' }, signal: abort.signal,
        body: JSON.stringify({ model: this.model(), messages: await this.wire(history), stream: true, web_search: true, mcp: true }),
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
        const w = chunk?.web_search;
        if (w?.state === 'unsupported') this.noSearch.set(true);
        else if (w) {
          searches[w.id] = { query: w.query, ...(w.state === 'done' ? { sources: w.sources ?? [] } : {}), ...(w.state === 'failed' ? { error: w.error || 'Failed' } : {}) };
          showSearches();
        }
        const use = chunk?.mcp;
        if (use?.state === 'unsupported') this.noTools.set(true);
        else if (use?.state === 'unavailable') this.toolProblems.update((l) => [...l, { server: use.server, error: use.error }]);
        else if (use) {
          tools[use.id] = {
            server: use.server, tool: use.tool, arguments: use.arguments, approval: use.approval,
            ...(use.state === 'done' ? { output: use.output ?? '' } : use.state === 'failed' ? { error: use.error || 'Failed' } : use.state === 'declined' ? { declined: true } : {}),
          };
          showTools();
        }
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
      const cut = searches.findIndex((s) => !s.sources && !s.error);
      if (cut >= 0 && this.messages().at(-1)?.role === 'assistant') {
        searches[cut] = { query: searches[cut].query, error: 'Stopped' };
        showSearches();
      }
      const open = tools.findIndex((t) => t.output === undefined && !t.error && !t.declined);
      if (open >= 0 && this.messages().at(-1)?.role === 'assistant') {
        tools[open] = { ...tools[open], approval: undefined, error: 'Stopped' };
        showTools();
      }
      // After a stop another reply may already be under way.
      if (this.abort === abort) {
        this.streaming.set(false);
        this.abort = null;
      }
      await this.persist();
    }
  }
}
