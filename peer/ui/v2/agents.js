// mtrxAI peer — coding agents panel (Alpine component).
// Drives agent sessions on this peer or, over P2P, on a paired peer (e.g. phone → desktop).
// Voice: record → /api/client/speech/transcribe (local or paired peer) → send; replies can be
// read aloud via /api/client/speech/synthesize with a browser speechSynthesis fallback.

function agentsPanel() {
  const blankMount = (i) => ({ host: '', container: i === 0 ? '/workspace' : '/workspace' + i, mode: 'rw' });
  return {
    mobile: false,
    active: false,
    view: 'list', // list | new | session | settings | pair
    target: 'local',
    remotes: [],
    info: null,
    infoError: '',
    sessions: [],
    loading: false,
    error: '',
    notice: '',
    models: [],
    form: { title: '', model: '', multi_model: '', approval_mode: '', network: '', execution: 'container', image: '', prompt: '', mounts: [blankMount(0)], advanced: false },
    browse: { open: false, idx: 0, path: null, dirs: [], roots: [], error: '' },
    current: null,
    items: [],
    toolIndex: {},
    lastSeq: 0,
    status: '',
    pendingApprovals: 0,
    todos: [],
    ctx: null,
    showTodos: true,
    // Multi-model mode: subtask trees of the open session (one per request), chart state.
    plans: [],
    planIdx: -1,
    planPinned: false,
    showPlan: true,
    selectedTask: null,
    taskFilter: null,
    settingsModels: [],
    schedules: [],
    sched: { multi_model: '', name: '', prompt: '', kind: 'daily', time: '08:00', every_minutes: 60, days: [1, 2, 3, 4, 5], at: '', reuse_session: false, approval_mode: 'auto' },
    settingsMcp: '',
    settingsRelays: '',
    pollGen: 0,
    input: '',
    sending: false,
    voice: { recording: false, busy: false, recorder: null, chunks: [], stream: null, timer: null, autoSend: true, speak: false, error: '', seconds: 0 },
    audioQueue: [],
    audioPlaying: false,
    settings: null,
    settingsRoots: '',
    settingsMsg: '',
    pairing: { code: '', qr: '', devices: [], name: '', pasteCode: '', msg: '', scanning: false, scanStream: null, scanTimer: null },

    async init(mobile) {
      this.mobile = !!mobile;
      try {
        this.voice.speak = localStorage.getItem('mtrxai_agent_speak') === '1';
        this.voice.autoSend = localStorage.getItem('mtrxai_agent_autosend') !== '0';
      } catch (_) {}
      await this.loadRemotes();
      let saved = null;
      try { saved = localStorage.getItem('mtrxai_agent_target'); } catch (_) {}
      if (saved && (saved === 'local' || this.remotes.some(r => r.remote_id === saved))) {
        this.target = saved;
      } else if (this.mobile && this.remotes.length) {
        this.target = this.remotes[0].remote_id;
      }
    },

    onActive(active) {
      const was = this.active;
      this.active = active;
      if (active && !was) {
        this.refresh();
        if (this.view === 'session' && this.current) this.startPolling();
      }
      if (!active) this.pollGen++;
    },

    isRemote() { return this.target !== 'local'; },
    targetName() {
      if (!this.isRemote()) return this.mobile ? 'This phone' : 'This peer';
      const r = this.remotes.find(r => r.remote_id === this.target);
      return r ? r.name : 'Remote peer';
    },

    async localApi(method, path, body) {
      const opts = { method, headers: {} };
      if (body !== undefined) {
        opts.headers['Content-Type'] = 'application/json';
        opts.body = JSON.stringify(body);
      }
      const res = await fetch(path, opts);
      const text = await res.text();
      let data = null;
      try { data = text ? JSON.parse(text) : {}; } catch (_) { data = { error: text }; }
      if (!res.ok) throw new Error((data && data.error) || text || ('HTTP ' + res.status));
      return data;
    },

    async api(method, path, body) {
      if (!this.isRemote()) return this.localApi(method, path, body);
      return this.localApi('POST', '/api/client/agent/remotes/' + encodeURIComponent(this.target) + '/call', {
        method, path, body: body === undefined ? null : body,
      });
    },

    async setTarget(t) {
      this.target = t;
      try { localStorage.setItem('mtrxai_agent_target', t); } catch (_) {}
      this.pollGen++;
      this.current = null;
      this.view = 'list';
      await this.refresh();
    },

    async loadRemotes() {
      try {
        const d = await this.localApi('GET', '/api/client/agent/remotes');
        this.remotes = d.remotes || [];
      } catch (_) {
        this.remotes = [];
      }
    },

    async refresh() {
      this.loading = true;
      this.error = '';
      try {
        this.info = await this.api('GET', '/api/client/agent/info');
        this.infoError = '';
        const d = await this.api('GET', '/api/client/agent/sessions');
        this.sessions = d.sessions || [];
      } catch (e) {
        this.infoError = e.message;
        this.sessions = [];
      } finally {
        this.loading = false;
      }
    },

    async loadModels() {
      try {
        const d = await this.api('GET', '/api/client/chat/models');
        this.models = (d.models || []).map(m => m.name).filter((v, i, a) => v && a.indexOf(v) === i);
      } catch (_) {
        this.models = [];
      }
      if (!this.form.model) {
        this.form.model = (this.info && this.info.default_model) || this.models[0] || '';
      }
    },

    // ---------------------------------------------------------------- new session
    async openNew() {
      this.form = {
        title: '', model: '', multi_model: '', approval_mode: (this.info && this.info.default_approval) || 'ask_writes',
        network: (this.info && this.info.default_network) || 'bridge', image: '', prompt: '',
        execution: this.defaultExecution(),
        mounts: [blankMount(0)], advanced: false,
      };
      const roots = (this.info && this.info.allowed_mount_roots) || [];
      if (roots.length) this.form.mounts[0].host = roots[0];
      this.view = 'new';
      await this.loadModels();
    },
    // Where a new session runs: the peer's default, unless that is not possible for this caller.
    defaultExecution() {
      const ex = (this.info && this.info.execution) || {};
      if (this.onDevice()) return 'host';
      if (ex.default === 'host' && ex.host_available) return 'host';
      return 'container';
    },
    // The target has no containers (a phone): hide every container option.
    onDevice() {
      return !!(this.info && this.info.execution && this.info.execution.container_supported === false);
    },
    hostAvailable() {
      return !!(this.info && this.info.execution && this.info.execution.host_available);
    },
    containerAvailable() {
      return !!(this.info && this.info.docker && this.info.docker.available);
    },
    engineLabel() {
      const d = (this.info && this.info.docker) || {};
      const names = { docker: 'Docker', podman: 'Podman', nerdctl: 'nerdctl' };
      return d.available ? ((names[d.engine] || 'Container engine') + (d.version ? ' ' + d.version : '')) : '';
    },
    addMount() { this.form.mounts.push(blankMount(this.form.mounts.length)); },
    removeMount(i) { this.form.mounts.splice(i, 1); },

    async openBrowse(i, path) {
      this.browse.open = true;
      this.browse.idx = i;
      this.browse.error = '';
      try {
        const q = path ? ('?path=' + encodeURIComponent(path)) : '';
        const d = await this.api('GET', '/api/client/agent/browse' + q);
        this.browse.path = d.path;
        this.browse.dirs = d.dirs || [];
        this.browse.roots = d.roots || [];
      } catch (e) {
        this.browse.error = e.message;
      }
    },
    browseUp() {
      if (!this.browse.path) return;
      if (this.browse.roots.includes(this.browse.path)) return this.openBrowse(this.browse.idx, null);
      const parent = this.browse.path.replace(/[\\/][^\\/]+$/, '');
      this.openBrowse(this.browse.idx, parent || null);
    },
    pickBrowse(path) {
      this.form.mounts[this.browse.idx].host = path || this.browse.path;
      this.browse.open = false;
    },
    baseName(p) { return (p || '').split(/[\\/]/).filter(Boolean).pop() || p; },

    async createSession() {
      this.error = '';
      const mounts = this.form.mounts
        .filter(m => (m.host || '').trim())
        .map(m => ({ host: m.host.trim(), container: (m.container || '').trim() || undefined, mode: m.mode }));
      const body = {
        title: this.form.title || undefined,
        model: this.form.model,
        approval_mode: this.form.approval_mode,
        network: this.form.execution === 'host' ? undefined : this.form.network,
        execution: this.form.execution || undefined,
        image: this.form.image || undefined,
        mounts,
        prompt: this.form.prompt || undefined,
        multi_model: this.form.multi_model || undefined,
      };
      this.sending = true;
      try {
        const d = await this.api('POST', '/api/client/agent/sessions', body);
        await this.openSession(d.session);
      } catch (e) {
        this.error = e.message;
      } finally {
        this.sending = false;
      }
    },

    // ---------------------------------------------------------------- session view
    async openSession(meta) {
      this.current = meta;
      this.items = [];
      this.toolIndex = {};
      this.lastSeq = 0;
      this.status = meta.status;
      this.pendingApprovals = 0;
      this.todos = meta.todos || [];
      this.ctx = null;
      this.plans = [];
      this.planIdx = -1;
      this.planPinned = false;
      this.selectedTask = null;
      this.taskFilter = null;
      this.view = 'session';
      this.input = '';
      this.startPolling(true);
    },

    async deleteSession(id) {
      if (!confirm('Delete this session and its sandbox container? Files in mounted folders stay.')) return;
      try {
        await this.api('DELETE', '/api/client/agent/sessions/' + id);
        if (this.current && this.current.id === id) {
          this.current = null;
          this.view = 'list';
        }
        await this.refresh();
      } catch (e) {
        this.error = e.message;
      }
    },

    startPolling(initial) {
      const gen = ++this.pollGen;
      let first = !!initial;
      const loop = async () => {
        while (gen === this.pollGen && this.view === 'session' && this.current) {
          const wait = first ? 0 : (this.isRemote() ? 2 : 20);
          try {
            const d = await this.api('GET', '/api/client/agent/sessions/' + this.current.id + '/events?after=' + this.lastSeq + '&wait=' + wait);
            if (gen !== this.pollGen) return;
            for (const ev of d.events || []) this.applyEvent(ev, !first);
            this.lastSeq = Math.max(this.lastSeq, d.last_seq || 0);
            this.status = d.status;
            if (this.current) this.current.approval_mode = d.approval_mode;
            this.error = '';
            if (first) this.$nextTick(() => this.scrollBottom());
            first = false;
          } catch (e) {
            this.error = e.message;
            await new Promise(r => setTimeout(r, 3000));
          }
          if (this.isRemote()) await new Promise(r => setTimeout(r, 1200));
          if (!this.active) return;
        }
      };
      loop();
    },

    applyEvent(ev, live) {
      const nearBottom = this.isNearBottom();
      switch (ev.type) {
        case 'user_message':
          this.items.push({ key: 'e' + ev.seq, kind: 'user', text: ev.text, voice: ev.via_voice });
          break;
        case 'assistant_message':
          this.items.push({ key: 'e' + ev.seq, kind: 'assistant', text: ev.text, task_id: ev.task_id || null });
          if (live && this.voice.speak) this.speak(ev.text);
          break;
        case 'tool_call': {
          const item = { key: 'e' + ev.seq, task_id: ev.task_id || null, kind: 'tool', call_id: ev.call_id, name: ev.name, args: ev.arguments || {}, output: null, ok: null, pending: false, approved: null, open: false };
          this.toolIndex[ev.call_id] = item;
          this.items.push(item);
          break;
        }
        case 'tool_result': {
          const it = this.toolIndex[ev.call_id];
          if (it) { it.output = ev.output; it.ok = ev.ok; }
          break;
        }
        case 'approval_required': {
          const it = this.toolIndex[ev.call_id];
          if (it) { it.pending = true; it.open = true; it.change = ev.change || null; it.challenge = ev.challenge; }
          if (live && ev.change && ev.change.owner_only && this.isRemote()) this.refreshInfo();
          this.pendingApprovals++;
          if (live && navigator.vibrate) navigator.vibrate(120);
          break;
        }
        case 'approval_resolved': {
          const it = this.toolIndex[ev.call_id];
          if (it) { it.pending = false; it.approved = ev.approved; it.by_device = ev.by_device || ''; it.pin = ''; }
          this.pendingApprovals = Math.max(0, this.pendingApprovals - 1);
          break;
        }
        case 'session_updated':
          if (live) this.reloadCurrent();
          break;
        case 'error':
          this.items.push({ key: 'e' + ev.seq, kind: 'error', text: ev.message, task_id: ev.task_id || null });
          break;
        case 'plan': {
          const i = this.plans.findIndex(p => p.id === ev.root.id);
          if (i >= 0) this.plans.splice(i, 1, ev.root); else this.plans.push(ev.root);
          if (!this.planPinned || this.planIdx < 0) this.planIdx = this.plans.length - 1;
          this.plans = this.plans.slice();
          break;
        }
        case 'todos':
          this.todos = ev.todos || [];
          break;
        case 'context':
          this.ctx = ev;
          (ev.warnings || []).forEach((w, i) => this.items.push({ key: 'e' + ev.seq + 'w' + i, kind: 'error', text: w }));
          break;
        default:
          break;
      }
      // Alpine needs a new reference for nested mutations made through the index.
      this.items = this.items.slice();
      if (nearBottom) this.$nextTick(() => this.scrollBottom());
    },

    isNearBottom() {
      const el = this.$refs && this.$refs.agentScroll;
      if (!el) return true;
      return el.scrollHeight - el.scrollTop - el.clientHeight < 120;
    },
    scrollBottom() {
      const el = this.$refs && this.$refs.agentScroll;
      if (el) el.scrollTop = el.scrollHeight;
    },

    toolSummary(it) {
      if (!it || !it.name) return '';
      const a = it.args || {};
      switch (it.name) {
        case 'bash': return '$ ' + (a.command || '');
        case 'read_file': return 'Read ' + (a.path || '');
        case 'write_file': return 'Write ' + (a.path || '') + (a.content ? ' (' + a.content.length + ' chars)' : '');
        case 'edit_file': return 'Edit ' + (a.path || '');
        case 'list_dir': return 'List ' + (a.path || '.');
        case 'find_files': return 'Find ' + (a.pattern || '') + (a.path ? ' in ' + a.path : '');
        case 'grep': return 'Search "' + (a.pattern || '') + '"' + (a.path ? ' in ' + a.path : '');
        case 'web_fetch': return 'Fetch ' + (a.url || '');
        case 'todo_write': return 'Update task list';
        case 'load_skill': return 'Use skill ' + (a.name || '');
        case 'schedule_task': return 'Schedule "' + (a.name || a.prompt || '') + '"';
        case 'read_preferences': return a.query ? 'Look up preferences for "' + a.query + '"' : 'Read your preferences';
        case 'save_preference': return 'Remember "' + (a.text || '') + '"';
        case 'delete_preference': return 'Forget preference ' + (a.id || '');
        case 'read_memory': return a.query ? 'Look up "' + a.query + '" in memory' : 'Read memory';
        case 'save_memory': return (a.scope === 'project' ? 'Remember for the whole project: "' : 'Note to self: "') + (a.text || '') + '"';
        case 'delete_memory': return 'Forget ' + (a.scope === 'project' ? 'project note ' : 'own note ') + (a.id || '');
        default: {
          if (!it.name.startsWith('mcp__')) return it.name;
          const p = it.name.split('__');
          return 'MCP ' + p[1] + ' → ' + p.slice(2).join('__');
        }
      }
    },
    ctxSummary() {
      if (!this.ctx) return '';
      const parts = [];
      if (this.ctx.skills && this.ctx.skills.length) parts.push(this.ctx.skills.length + ' skill(s)');
      if (this.ctx.mcp_tools && this.ctx.mcp_tools.length) parts.push(this.ctx.mcp_tools.length + ' MCP tool(s)');
      if (this.ctx.instructions) parts.push('AGENTS.md');
      return parts.join(' · ');
    },
    // ---------------------------------------------------------------- multi-model plan chart
    profileName(meta) { return meta && meta.multi_model ? meta.multi_model.name : ''; },
    profileById(id) { return ((this.info && this.info.multi_model_profiles) || []).find(p => p.id === id) || null; },
    routeSummary(p) {
      if (!p) return [];
      return (p.routes || []).map(r => r.task + (r.effort ? ' (' + r.effort + ')' : '') + ' → ' + r.model);
    },
    currentPlan() { return this.plans[this.planIdx] || null; },
    pickPlan(i) { this.planIdx = Number(i); this.planPinned = this.planIdx !== this.plans.length - 1; this.selectedTask = null; this.taskFilter = null; },
    findTask(id, node) {
      node = node || this.currentPlan();
      if (!node || !id) return null;
      if (node.id === id) return node;
      for (const c of node.children || []) { const f = this.findTask(id, c); if (f) return f; }
      return null;
    },
    taskById(id) {
      for (const p of this.plans) { const f = this.findTask(id, p); if (f) return f; }
      return null;
    },
    subtreeIds(node) {
      const out = [node.id];
      (node.children || []).forEach(c => out.push(...this.subtreeIds(c)));
      return out;
    },
    planLeaves(node) {
      if (!node) return [];
      if (!node.children || !node.children.length) return [node];
      return node.children.flatMap(c => this.planLeaves(c));
    },
    planProgress() {
      const leaves = this.planLeaves(this.currentPlan()).filter(n => n.depth > 0);
      return leaves.filter(n => n.status === 'done').length + '/' + leaves.length;
    },
    taskStatusLabel(s) {
      return ({ pending: 'Waiting', planning: 'Planning…', running: 'Running…', done: 'Done', failed: 'Failed', skipped: 'Skipped', cancelled: 'Cancelled' })[s] || s;
    },
    taskDuration(n) {
      if (!n || !n.started_at) return '';
      const end = n.finished_at || Math.floor(Date.now() / 1000);
      const s = Math.max(0, end - n.started_at);
      return s < 60 ? s + 's' : Math.floor(s / 60) + 'm ' + (s % 60) + 's';
    },
    selectTask(id) {
      this.selectedTask = this.selectedTask === id ? null : id;
      if (!this.selectedTask) this.taskFilter = null;
    },
    toggleTaskFilter() {
      const n = this.findTask(this.selectedTask);
      this.taskFilter = this.taskFilter || !n ? null : this.subtreeIds(n);
    },
    onPlanClick(ev) {
      const g = ev.target.closest('[data-task]');
      if (g) this.selectTask(g.getAttribute('data-task'));
    },
    visibleItems() {
      const f = this.taskFilter;
      let prev = null;
      const out = [];
      for (const it of this.items) {
        if (f && !(it.task_id && f.includes(it.task_id))) continue;
        const tag = it.task_id && it.task_id !== prev ? this.taskById(it.task_id) : null;
        if (it.task_id || it.kind === 'user' || (it.kind === 'assistant' && !it.task_id)) prev = it.task_id || null;
        out.push({ it, tag });
      }
      return out;
    },
    // Tree chart as an SVG string: leaves get consecutive columns, parents sit centred above
    // their children; colour = status, the dot = estimated effort.
    planSvg() {
      const root = this.currentPlan();
      if (!root) return '';
      const W = 176, H = 62, GX = 16, GY = 34, P = 8;
      const esc = (t) => String(t == null ? '' : t).replace(/[&<>"']/g, c => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' })[c]);
      const cut = (t, n) => { t = String(t || ''); return t.length > n ? t.slice(0, n - 1) + '…' : t; };
      const pos = new Map();
      let col = 0, maxD = 0;
      const place = (n, d) => {
        maxD = Math.max(maxD, d);
        let cx;
        const kids = n.children || [];
        if (!kids.length) { cx = col; col += 1; } else {
          const xs = kids.map(c => place(c, d + 1));
          cx = (xs[0] + xs[xs.length - 1]) / 2;
        }
        pos.set(n.id, { x: P + cx * (W + GX), y: P + d * (H + GY), n });
        return cx;
      };
      place(root, 0);
      const width = P * 2 + col * (W + GX) - GX, height = P * 2 + (maxD + 1) * (H + GY) - GY;
      const colors = {
        pending: ['#1e293b', '#475569'], planning: ['#2e1065', '#a78bfa'], running: ['#172554', '#60a5fa'],
        done: ['#052e16', '#4ade80'], failed: ['#450a0a', '#f87171'], skipped: ['#1e293b', '#64748b'], cancelled: ['#1e293b', '#64748b'],
      };
      const effortColor = { low: '#4ade80', medium: '#fbbf24', high: '#f87171' };
      const icon = { pending: '○', planning: '✎', running: '▸', done: '✓', failed: '✗', skipped: '–', cancelled: '–' };
      let edges = '', nodes = '';
      for (const { x, y, n } of pos.values()) {
        for (const c of n.children || []) {
          const q = pos.get(c.id);
          const x1 = x + W / 2, y1 = y + H, x2 = q.x + W / 2, y2 = q.y, my = (y1 + y2) / 2;
          edges += '<path d="M' + x1 + ' ' + y1 + ' C' + x1 + ' ' + my + ' ' + x2 + ' ' + my + ' ' + x2 + ' ' + y2 + '" fill="none" stroke="#475569" stroke-width="1.5"/>';
        }
        const [fill, stroke] = colors[n.status] || colors.pending;
        const sel = this.selectedTask === n.id;
        const active = n.status === 'running' || n.status === 'planning';
        const sub = n.depth === 0 ? 'request · planner' : (n.task + ' · ' + n.effort + ' effort');
        nodes += '<g data-task="' + esc(n.id) + '" style="cursor:pointer">'
          + '<title>' + esc(n.title + '\n' + this.taskStatusLabel(n.status) + ' · ' + n.model + (n.route_note ? ' (' + n.route_note + ')' : '')) + '</title>'
          + '<rect x="' + x + '" y="' + y + '" width="' + W + '" height="' + H + '" rx="8" fill="' + fill + '" stroke="' + (sel ? '#f8fafc' : stroke) + '" stroke-width="' + (sel ? 2.5 : 1.5) + '">'
          + (active ? '<animate attributeName="stroke-opacity" values="1;0.35;1" dur="1.6s" repeatCount="indefinite"/>' : '') + '</rect>'
          + '<text x="' + (x + 10) + '" y="' + (y + 18) + '" fill="' + stroke + '" font-size="12" font-weight="600">' + esc(icon[n.status] || '') + '</text>'
          + '<text x="' + (x + 24) + '" y="' + (y + 18) + '" fill="#e2e8f0" font-size="12" font-weight="600">' + esc(cut(n.title, 20)) + '</text>'
          + (n.depth > 0 ? '<circle cx="' + (x + W - 12) + '" cy="' + (y + 14) + '" r="4" fill="' + (effortColor[n.effort] || '#94a3b8') + '"/>' : '')
          + '<text x="' + (x + 10) + '" y="' + (y + 36) + '" fill="#94a3b8" font-size="10.5">' + esc(cut(sub, 30)) + '</text>'
          + '<text x="' + (x + 10) + '" y="' + (y + 52) + '" fill="#cbd5e1" font-size="10.5" font-family="ui-monospace,monospace">' + esc(cut(n.model, 26)) + '</text>'
          + '</g>';
      }
      return '<svg xmlns="http://www.w3.org/2000/svg" width="' + width + '" height="' + height + '" viewBox="0 0 ' + width + ' ' + height + '" role="img" aria-label="Subtask plan">' + edges + nodes + '</svg>';
    },

    todoIcon(t) { return t.status === 'completed' ? '✓' : (t.status === 'in_progress' ? '▸' : '○'); },
    toolDetail(it) {
      if (!it || !it.name) return '';
      const a = it.args || {};
      if (it.name === 'edit_file') return '--- old\n' + (a.old_string || '') + '\n+++ new\n' + (a.new_string || '');
      if (it.name === 'write_file') return a.content || '';
      if (it.name === 'bash') return a.command || '';
      return JSON.stringify(a, null, 2);
    },
    renderMd(text) {
      try {
        if (window.marked && window.DOMPurify) return DOMPurify.sanitize(marked.parse(text || ''));
      } catch (_) {}
      const d = document.createElement('div');
      d.textContent = text || '';
      return d.innerHTML;
    },
    statusLabel(s) {
      return ({ idle: 'Idle', starting: 'Starting sandbox…', running: 'Working…', waiting_approval: 'Waiting for approval', error: 'Error' })[s] || s || '';
    },
    statusClass(s) {
      return ({ running: 'text-blue-300', starting: 'text-blue-300', waiting_approval: 'text-amber-300', error: 'text-red-300' })[s] || 'text-slate-400';
    },
    busy() { return ['running', 'starting', 'waiting_approval'].includes(this.status); },

    async send(text, viaVoice) {
      const t = (text !== undefined ? text : this.input || '').trim();
      if (!t || !this.current) return;
      this.sending = true;
      try {
        await this.api('POST', '/api/client/agent/sessions/' + this.current.id + '/messages', { text: t, via_voice: !!viaVoice });
        if (text === undefined) this.input = '';
        this.status = 'running';
        if (this.isRemote()) this.startPolling();
      } catch (e) {
        this.error = e.message;
      } finally {
        this.sending = false;
      }
    },
    /** What an agent's configuration change would do, one line per change. */
    changeText(it) {
      const c = it && it.change;
      if (!c) return '';
      return [c.title]
        .concat(it.args && it.args.reason ? ["Agent's reason: " + it.args.reason] : [])
        .concat(c.changes.map(x => x.label + ': ' + (x.from ? x.from + ' → ' : '') + (x.to || 'removed')))
        .concat((c.warnings || []).map(w => '⚠ ' + w))
        .concat(this.canApprove(it) ? [] : ['To approve this here, set an approval PIN for this device on the computer the agent runs on, in Agents, Devices.'])
        .join('\n');
    },
    needsPin(it) { return !!(it && it.change && it.change.owner_only && this.isRemote()); },
    canApprove(it) { return !this.needsPin(it) || !!(this.info && this.info.device_approvals === 'on'); },
    async refreshInfo() {
      try { this.info = await this.api('GET', '/api/client/agent/info'); } catch (_) {}
    },
    async reloadCurrent() {
      const id = this.current && this.current.id;
      try {
        const d = await this.api('GET', '/api/client/agent/sessions/' + id);
        if (this.current && this.current.id === id) this.current = d.session;
      } catch (_) {}
    },
    async approve(it, ok, always) {
      try {
        await this.api('POST', '/api/client/agent/sessions/' + this.current.id + '/approvals/' + encodeURIComponent(it.call_id), { approve: ok, always: !!always, challenge: it.challenge, pin: ok && it.pin ? it.pin : undefined });
        it.pin = '';
        it.pending = false;
        it.approved = ok;
        this.items = this.items.slice();
      } catch (e) {
        this.error = e.message;
      }
    },
    async cancelRun() {
      try { await this.api('POST', '/api/client/agent/sessions/' + this.current.id + '/cancel'); } catch (e) { this.error = e.message; }
    },
    backToList() {
      this.pollGen++;
      this.view = 'list';
      this.current = null;
      this.refresh();
    },

    // ---------------------------------------------------------------- schedules
    async openSchedules() {
      this.view = 'schedules';
      this.error = '';
      await this.loadSchedules();
      if (!this.models.length) await this.loadModels();
      if (!this.form.mounts.length || !this.form.mounts[0].host) {
        this.form.mounts = [blankMount(0)];
        const roots = (this.info && this.info.allowed_mount_roots) || [];
        if (roots.length) this.form.mounts[0].host = roots[0];
      }
    },
    async loadSchedules() {
      try {
        const d = await this.api('GET', '/api/client/agent/schedules');
        this.schedules = d.schedules || [];
      } catch (e) {
        this.error = e.message;
      }
    },
    scheduleText(t) {
      const s = t.schedule || {};
      const dn = ['', 'Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat', 'Sun'];
      switch (s.kind) {
        case 'once': return 'Once, ' + this.fmtTime(s.at);
        case 'interval': return 'Every ' + s.every_minutes + ' min';
        case 'daily': return 'Daily at ' + s.time;
        case 'weekly': return (s.days || []).map(d => dn[d]).join(', ') + ' at ' + s.time;
        default: return '';
      }
    },
    toggleDay(d) {
      const i = this.sched.days.indexOf(d);
      if (i >= 0) this.sched.days.splice(i, 1); else this.sched.days.push(d);
    },
    async createSchedule() {
      const k = this.sched.kind;
      let schedule;
      if (k === 'once') {
        const at = Math.floor(new Date(this.sched.at).getTime() / 1000);
        if (!at) { this.error = 'Pick a date and time.'; return; }
        schedule = { kind: 'once', at };
      } else if (k === 'interval') {
        schedule = { kind: 'interval', every_minutes: Number(this.sched.every_minutes) || 60 };
      } else if (k === 'weekly') {
        schedule = { kind: 'weekly', days: this.sched.days.slice().sort(), time: this.sched.time };
      } else {
        schedule = { kind: 'daily', time: this.sched.time };
      }
      const mounts = this.form.mounts
        .filter(m => (m.host || '').trim())
        .map(m => ({ host: m.host.trim(), container: (m.container || '').trim() || undefined, mode: m.mode }));
      try {
        await this.api('POST', '/api/client/agent/schedules', {
          name: this.sched.name || undefined, prompt: this.sched.prompt, model: this.form.model,
          multi_model: this.sched.multi_model || undefined,
          schedule, mounts, approval_mode: this.sched.approval_mode, reuse_session: this.sched.reuse_session,
        });
        this.sched.name = '';
        this.sched.prompt = '';
        await this.loadSchedules();
      } catch (e) {
        this.error = e.message;
      }
    },
    async toggleSchedule(t) {
      try {
        await this.api('PUT', '/api/client/agent/schedules/' + t.id, { enabled: !t.enabled });
        await this.loadSchedules();
      } catch (e) { this.error = e.message; }
    },
    async runSchedule(t) {
      try {
        const d = await this.api('POST', '/api/client/agent/schedules/' + t.id + '/run');
        await this.loadSchedules();
        const s = await this.api('GET', '/api/client/agent/sessions/' + d.session_id);
        await this.openSession(s.session);
      } catch (e) { this.error = e.message; }
    },
    async deleteSchedule(t) {
      if (!confirm('Delete scheduled task "' + t.name + '"?')) return;
      try {
        await this.api('DELETE', '/api/client/agent/schedules/' + t.id);
        await this.loadSchedules();
      } catch (e) { this.error = e.message; }
    },

    // ---------------------------------------------------------------- voice
    toggleSpeak() {
      this.voice.speak = !this.voice.speak;
      try { localStorage.setItem('mtrxai_agent_speak', this.voice.speak ? '1' : '0'); } catch (_) {}
      if (!this.voice.speak) this.stopAudio();
    },
    toggleAutoSend() {
      this.voice.autoSend = !this.voice.autoSend;
      try { localStorage.setItem('mtrxai_agent_autosend', this.voice.autoSend ? '1' : '0'); } catch (_) {}
    },
    async toggleRecord(dest) {
      if (this.voice.recording) return this.stopRecord();
      this.voice.error = '';
      if (!navigator.mediaDevices || !window.MediaRecorder) {
        this.voice.error = 'Voice recording is not supported in this browser.';
        return;
      }
      try {
        const stream = await navigator.mediaDevices.getUserMedia({ audio: true });
        const prefs = ['audio/webm;codecs=opus', 'audio/ogg;codecs=opus', 'audio/mp4', 'audio/webm'];
        const mimeType = prefs.find(m => MediaRecorder.isTypeSupported && MediaRecorder.isTypeSupported(m)) || '';
        const rec = new MediaRecorder(stream, mimeType ? { mimeType, audioBitsPerSecond: 32000 } : undefined);
        this.voice.chunks = [];
        rec.ondataavailable = (e) => { if (e.data && e.data.size) this.voice.chunks.push(e.data); };
        rec.onstop = () => this.finishRecord(rec.mimeType || mimeType || 'audio/webm', dest);
        rec.start(250);
        this.voice.recorder = rec;
        this.voice.stream = stream;
        this.voice.recording = true;
        this.voice.seconds = 0;
        this.voice.timer = setInterval(() => {
          this.voice.seconds++;
          if (this.voice.seconds >= 60) this.stopRecord();
        }, 1000);
      } catch (e) {
        this.voice.error = 'Microphone unavailable: ' + e.message;
      }
    },
    stopRecord() {
      clearInterval(this.voice.timer);
      this.voice.recording = false;
      try { this.voice.recorder && this.voice.recorder.state !== 'inactive' && this.voice.recorder.stop(); } catch (_) {}
      if (this.voice.stream) this.voice.stream.getTracks().forEach(t => t.stop());
      this.voice.stream = null;
    },
    blobToBase64(blob) {
      return new Promise((resolve, reject) => {
        const r = new FileReader();
        r.onload = () => resolve(String(r.result).split(',')[1] || '');
        r.onerror = reject;
        r.readAsDataURL(blob);
      });
    },
    async finishRecord(mime, dest) {
      const blob = new Blob(this.voice.chunks, { type: mime });
      this.voice.chunks = [];
      if (blob.size < 1200) { this.voice.error = 'Recording too short.'; return; }
      this.voice.busy = true;
      try {
        const audio_b64 = await this.blobToBase64(blob);
        // Transcription runs on this peer's speech backend or on a paired peer.
        const d = await this.localApi('POST', '/api/client/speech/transcribe', { audio_b64, mime });
        const text = (d.text || '').trim();
        if (!text) { this.voice.error = 'No speech recognised.'; return; }
        if (dest === 'new') {
          this.form.prompt = this.form.prompt ? this.form.prompt + ' ' + text : text;
        } else if (this.voice.autoSend && this.current) {
          await this.send(text, true);
        } else {
          this.input = this.input ? this.input + ' ' + text : text;
        }
      } catch (e) {
        this.voice.error = e.message;
      } finally {
        this.voice.busy = false;
      }
    },
    plainText(md) {
      return (md || '')
        .replace(/```[\s\S]*?```/g, ' (code omitted) ')
        .replace(/`([^`]*)`/g, '$1')
        .replace(/[#*_>~-]+/g, ' ')
        .replace(/\[([^\]]+)\]\([^)]+\)/g, '$1')
        .replace(/\s+/g, ' ')
        .trim()
        .slice(0, 1500);
    },
    async speak(md) {
      const text = this.plainText(md);
      if (!text) return;
      try {
        const d = await this.localApi('POST', '/api/client/speech/synthesize', { text });
        this.audioQueue.push('data:' + (d.mime || 'audio/mpeg') + ';base64,' + d.audio_b64);
        this.playNext();
      } catch (_) {
        if (window.speechSynthesis) {
          const u = new SpeechSynthesisUtterance(text);
          u.lang = navigator.language || 'en-US';
          window.speechSynthesis.speak(u);
        }
      }
    },
    playNext() {
      if (this.audioPlaying || !this.audioQueue.length) return;
      const src = this.audioQueue.shift();
      const a = new Audio(src);
      this.audioPlaying = true;
      this._audio = a;
      const done = () => { this.audioPlaying = false; this.playNext(); };
      a.onended = done;
      a.onerror = done;
      a.play().catch(done);
    },
    stopAudio() {
      this.audioQueue = [];
      if (this._audio) { try { this._audio.pause(); } catch (_) {} }
      this.audioPlaying = false;
      if (window.speechSynthesis) window.speechSynthesis.cancel();
    },

    // ---------------------------------------------------------------- settings (this peer)
    async openSettings() {
      this.view = 'settings';
      this.settingsMsg = '';
      try {
        this.settings = await this.localApi('GET', '/api/client/agent/config');
        this.settingsRoots = (this.settings.allowed_mount_roots || []).join('\n');
        this.settingsMcp = JSON.stringify(this.settings.mcp_servers || [], null, 2);
        this.settingsRelays = (this.settings.relay_addrs || []).join('\n');
        this.settings.multi_model_profiles = (this.settings.multi_model_profiles || []).map(p => this.editableProfile(p));
      } catch (e) {
        this.settingsMsg = e.message;
      }
      try {
        const d = await this.localApi('GET', '/api/client/chat/models');
        this.settingsModels = (d.models || []).map(m => m.name).filter((v, i, a) => v && a.indexOf(v) === i);
      } catch (_) { this.settingsModels = []; }
    },
    editableProfile(p) {
      return {
        id: p.id || '', name: p.name || '', description: p.description || '', planner_model: p.planner_model || '',
        max_depth: p.max_depth == null ? 2 : p.max_depth, max_subtasks: p.max_subtasks || 6,
        routes: (p.routes || []).map(r => ({ task: r.task || '', effort: r.effort || '', model: r.model || '', description: r.description || '' })),
      };
    },
    addProfile(example) {
      const m = (this.settings && this.settings.default_model) || this.settingsModels[0] || '';
      const routes = example ? [
        { task: 'planning', effort: '', model: m, description: 'Break down the work, design the approach, write specs' },
        { task: 'coding', effort: 'low', model: m, description: 'Small, local code changes and fixes' },
        { task: 'coding', effort: 'high', model: m, description: 'Large features, refactors across many files' },
        { task: 'review', effort: '', model: m, description: 'Review the changes, run tests, report problems' },
        { task: 'research', effort: '', model: m, description: 'Read docs or code and answer questions, no edits' },
      ] : [{ task: 'coding', effort: '', model: m, description: '' }];
      this.settings.multi_model_profiles.push(this.editableProfile({
        name: example ? 'Plan · code · review' : 'New profile', planner_model: m, routes,
      }));
    },
    removeProfile(i) { this.settings.multi_model_profiles.splice(i, 1); },
    addRoute(p) { p.routes.push({ task: '', effort: '', model: '', description: '' }); },
    removeRoute(p, i) { p.routes.splice(i, 1); },
    cleanProfiles() {
      return (this.settings.multi_model_profiles || []).map(p => ({
        id: p.id || undefined, name: p.name, description: p.description || '',
        planner_model: (p.planner_model || '').trim() || null,
        max_depth: Number(p.max_depth) || 0, max_subtasks: Number(p.max_subtasks) || 6,
        routes: p.routes.filter(r => (r.task || '').trim() || (r.model || '').trim()).map(r => ({
          task: r.task, model: r.model, description: r.description || '', effort: r.effort || null,
        })),
      }));
    },
    async saveSettings() {
      let mcp;
      try {
        mcp = JSON.parse(this.settingsMcp || '[]');
        if (!Array.isArray(mcp)) throw new Error('must be a JSON array');
      } catch (e) {
        this.settingsMsg = 'MCP servers: ' + e.message;
        return;
      }
      const s = this.settings;
      const body = {
        enabled: s.enabled, self_configuration: s.self_configuration !== false, docker_bin: s.docker_bin, docker_runtime: s.docker_runtime || '',
        container_engine: s.container_engine || 'auto', default_execution: s.default_execution || 'container',
        allow_host_for_remote: !!s.allow_host_for_remote, host_shell: s.host_shell || '',
        default_image: s.default_image, default_network: s.default_network,
        run_as_host_user: s.run_as_host_user, memory_limit: s.memory_limit, cpu_limit: s.cpu_limit,
        pids_limit: Number(s.pids_limit) || 512, max_steps: Number(s.max_steps) || 40,
        command_timeout_secs: Number(s.command_timeout_secs) || 300,
        default_approval: s.default_approval, default_model: s.default_model || '',
        system_prompt_extra: s.system_prompt_extra || '',
        allowed_mount_roots: this.settingsRoots.split('\n').map(x => x.trim()).filter(Boolean),
        speech: s.speech,
        mcp_servers: mcp,
        skills_dir: s.skills_dir || '',
        relay_addrs: this.settingsRelays.split('\n').map(x => x.trim()).filter(Boolean),
        multi_model_profiles: this.cleanProfiles(),
      };
      try {
        this.settings = await this.localApi('PUT', '/api/client/agent/config', body);
        this.settingsRoots = (this.settings.allowed_mount_roots || []).join('\n');
        this.settingsMcp = JSON.stringify(this.settings.mcp_servers || [], null, 2);
        this.settingsRelays = (this.settings.relay_addrs || []).join('\n');
        this.settings.multi_model_profiles = (this.settings.multi_model_profiles || []).map(p => this.editableProfile(p));
        this.settingsMsg = 'Saved. MCP changes apply to new sessions.';
        if (!this.isRemote()) this.info = await this.localApi('GET', '/api/client/agent/info');
      } catch (e) {
        this.settingsMsg = e.message;
      }
    },

    // ---------------------------------------------------------------- pairing
    async openPair() {
      this.view = 'pair';
      this.pairing.msg = '';
      this.pairing.code = '';
      this.pairing.qr = '';
      await this.loadRemotes();
      if (!this.mobile) await this.loadDevices();
    },
    async loadDevices() {
      try {
        const d = await this.localApi('GET', '/api/client/agent/devices');
        this.pairing.devices = d.devices || [];
      } catch (_) {
        this.pairing.devices = [];
      }
    },
    async createPairing() {
      this.pairing.msg = '';
      try {
        const d = await this.localApi('POST', '/api/client/agent/pairing', { name: this.pairing.name || undefined });
        this.pairing.code = d.code;
        this.pairing.qr = this.qrDataUrl(d.code);
        await this.loadDevices();
      } catch (e) {
        this.pairing.msg = e.message;
      }
    },
    qrDataUrl(text) {
      try {
        if (typeof qrcode !== 'function') return '';
        const qr = qrcode(0, 'L');
        qr.addData(text);
        qr.make();
        return qr.createDataURL(4, 8);
      } catch (_) {
        return '';
      }
    },
    async copyCode() {
      try {
        await navigator.clipboard.writeText(this.pairing.code);
        this.pairing.msg = 'Pairing code copied.';
      } catch (_) {
        this.pairing.msg = 'Select the code and copy it manually.';
      }
    },
    async setApprovalPin(d) {
      const pin = prompt('Approval PIN for ' + d.name + ' (6 characters or more). With it, the device can approve changes to this peer. Leave empty to turn this off.');
      if (pin === null) return;
      try {
        await this.localApi('PUT', '/api/client/agent/devices/' + d.device_id + '/approval-pin', { pin: pin || null });
        await this.loadDevices();
      } catch (e) {
        this.pairing.msg = e.message;
      }
    },
    async revokeDevice(id) {
      if (!confirm('Revoke this device? It will no longer control this peer.')) return;
      try {
        await this.localApi('DELETE', '/api/client/agent/devices/' + id);
        await this.loadDevices();
      } catch (e) {
        this.pairing.msg = e.message;
      }
    },
    async addRemote(code) {
      const c = (code || this.pairing.pasteCode || '').trim();
      if (!c) return;
      this.pairing.msg = 'Pairing…';
      try {
        const d = await this.localApi('POST', '/api/client/agent/remotes', { code: c });
        this.pairing.pasteCode = '';
        await this.loadRemotes();
        this.pairing.msg = d.warning ? d.warning : ('Paired with ' + d.remote.name + '.');
        await this.setTarget(d.remote.remote_id);
      } catch (e) {
        this.pairing.msg = e.message;
      }
    },
    async removeRemote(id) {
      if (!confirm('Forget this paired peer?')) return;
      try {
        await this.localApi('DELETE', '/api/client/agent/remotes/' + id);
        await this.loadRemotes();
        if (this.target === id) await this.setTarget('local');
      } catch (e) {
        this.pairing.msg = e.message;
      }
    },
    canScan() { return 'BarcodeDetector' in window && !!(navigator.mediaDevices && navigator.mediaDevices.getUserMedia); },
    async startScan() {
      if (!this.canScan()) { this.pairing.msg = 'QR scanning is not supported here; paste the code instead.'; return; }
      try {
        const detector = new BarcodeDetector({ formats: ['qr_code'] });
        const stream = await navigator.mediaDevices.getUserMedia({ video: { facingMode: 'environment' } });
        this.pairing.scanning = true;
        this.pairing.scanStream = stream;
        await this.$nextTick();
        const video = this.$refs.scanVideo;
        video.srcObject = stream;
        await video.play();
        this.pairing.scanTimer = setInterval(async () => {
          try {
            const codes = await detector.detect(video);
            const hit = codes.find(c => (c.rawValue || '').startsWith('mtrxai-pair:'));
            if (hit) {
              this.stopScan();
              await this.addRemote(hit.rawValue);
            }
          } catch (_) {}
        }, 400);
      } catch (e) {
        this.stopScan();
        this.pairing.msg = 'Camera unavailable: ' + e.message;
      }
    },
    stopScan() {
      clearInterval(this.pairing.scanTimer);
      if (this.pairing.scanStream) this.pairing.scanStream.getTracks().forEach(t => t.stop());
      this.pairing.scanStream = null;
      this.pairing.scanning = false;
    },
    fmtTime(ts) {
      if (!ts) return '';
      const d = new Date(ts * 1000);
      return d.toLocaleString([], { month: 'short', day: 'numeric', hour: '2-digit', minute: '2-digit' });
    },
  };
}
window.agentsPanel = agentsPanel;
