// mtrxAI peer — camera vision panel (Alpine component).
// Live object detection on the camera video; tap a box (or "Analyze frame") to run OCR and/or an
// LLM on that region. Inference never runs in the page: requests go to this peer's
// /api/client/vision/* API, which uses its own engines or forwards to the paired desktop.

function cameraPanel() {
  const MODES = [
    { id: 'ocr_llm', label: 'Read + ask AI', hint: 'OCR, then a vision model gets the image and the text' },
    { id: 'ocr', label: 'Read text', hint: 'OCR only' },
    { id: 'llm', label: 'Ask AI', hint: 'A vision model looks at the image' },
    { id: 'ocr_text_llm', label: 'Read, ask AI (text)', hint: 'OCR, then any chat model gets only the text' },
  ];
  // Base64 budget for one request forwarded to a paired peer (see mtrxai_protocol::vision).
  const MAX_REMOTE_B64 = 700 * 1024;
  const sleep = (ms) => new Promise(r => setTimeout(r, ms));

  return {
    modes: MODES,
    mobile: false,
    active: false,
    status: null,
    statusError: '',
    models: [],
    // camera
    running: false,
    starting: false,
    stream: null,
    facing: 'environment',
    videoW: 16,
    videoH: 9,
    gen: 0,
    // live detection
    live: true,
    threshold: 0.5,
    detections: [],
    inflight: false,
    lastMs: 0,
    fps: 0,
    source: '',
    error: '',
    // tap sheet
    sheet: { open: false, label: '', crop: '', mime: 'image/jpeg', b64: '', mode: 'ocr_llm', prompt: '', model: '', busy: false, result: null, error: '' },
    // settings (local peer)
    showSettings: false,
    vcfg: null,
    settingsMsg: '',
    preparing: false,

    async init(mobile) {
      this.mobile = !!mobile;
      try {
        const t = parseFloat(localStorage.getItem('mtrxai_camera_threshold'));
        if (t >= 0.05 && t <= 0.99) this.threshold = t;
        const m = localStorage.getItem('mtrxai_camera_mode');
        if (MODES.some(x => x.id === m)) this.sheet.mode = m;
        this.sheet.model = localStorage.getItem('mtrxai_camera_model') || '';
      } catch (_) {}
      document.addEventListener('visibilitychange', () => {
        if (document.hidden && this.running) this.stopCamera();
      });
    },

    onActive(active) {
      const was = this.active;
      this.active = active;
      if (active && !was) this.refreshStatus();
      if (!active && this.running) this.stopCamera();
    },

    async api(method, path, body) {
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

    async refreshStatus() {
      try {
        this.status = await this.api('GET', '/api/client/vision/status');
        this.statusError = '';
      } catch (e) {
        this.statusError = e.message;
      }
      await this.loadModels();
    },

    // Where the analysis will run decides whose model list we show.
    inferenceHost() {
      const s = this.status;
      if (!s) return '';
      if (s.local_available) return this.mobile ? 'this phone' : 'this peer';
      const r = (s.paired_remotes || [])[0];
      return r ? r.name : '';
    },

    async loadModels() {
      let list = [];
      try {
        const s = this.status;
        if (s && !s.local_available && s.use_paired_remotes && (s.paired_remotes || []).length) {
          const r = s.paired_remotes[0];
          const d = await this.api('POST', '/api/client/agent/remotes/' + encodeURIComponent(r.remote_id) + '/call',
            { method: 'GET', path: '/api/client/chat/models', body: null });
          list = (d && d.models) || [];
        } else {
          const d = await this.api('GET', '/api/client/chat/models');
          list = d.models || [];
        }
      } catch (_) {}
      this.models = list;
    },

    modelLabel(m) {
      return m.name + (m.vision ? ' (vision)' : '') + (m.location === 'remote' ? ' · remote' : '');
    },

    // ------------------------------------------------------------------ camera

    canUseCamera() {
      return !!(navigator.mediaDevices && navigator.mediaDevices.getUserMedia);
    },

    async startCamera() {
      if (this.running || this.starting) return;
      this.error = '';
      if (!this.canUseCamera()) {
        this.error = 'Camera not available in this browser (it needs HTTPS or the mtrxAI app).';
        return;
      }
      this.starting = true;
      try {
        this.stream = await navigator.mediaDevices.getUserMedia({
          video: { facingMode: this.facing, width: { ideal: 1280 }, height: { ideal: 720 } },
          audio: false,
        });
        const v = this.$refs.video;
        v.srcObject = this.stream;
        await v.play().catch(() => {});
        await new Promise(res => {
          if (v.videoWidth) return res();
          v.onloadedmetadata = () => res();
          setTimeout(res, 2000);
        });
        this.videoW = v.videoWidth || 16;
        this.videoH = v.videoHeight || 9;
        this.running = true;
        this.detections = [];
        const gen = ++this.gen;
        this.loop(gen);
      } catch (e) {
        this.error = 'Cannot open the camera: ' + (e.message || e.name || e);
        this.stopCamera();
      } finally {
        this.starting = false;
      }
    },

    stopCamera() {
      this.gen++;
      this.running = false;
      if (this.stream) this.stream.getTracks().forEach(t => t.stop());
      this.stream = null;
      const v = this.$refs.video;
      if (v) v.srcObject = null;
      this.detections = [];
      this.inflight = false;
    },

    async flipCamera() {
      this.facing = this.facing === 'environment' ? 'user' : 'environment';
      if (this.running) {
        this.stopCamera();
        await this.startCamera();
      }
    },

    toggleLive() {
      this.live = !this.live;
      if (!this.live) this.detections = [];
    },

    setThreshold(v) {
      this.threshold = Math.min(0.95, Math.max(0.1, parseFloat(v) || 0.5));
      try { localStorage.setItem('mtrxai_camera_threshold', String(this.threshold)); } catch (_) {}
    },

    // Draw the current video frame (or a region of it) into a JPEG, at most `maxSide` px.
    grab(region, maxSide, quality) {
      const v = this.$refs.video;
      const vw = v.videoWidth, vh = v.videoHeight;
      if (!vw || !vh) return null;
      const [rx, ry, rw, rh] = region || [0, 0, 1, 1];
      const sx = Math.max(0, rx * vw), sy = Math.max(0, ry * vh);
      const sw = Math.min(vw - sx, rw * vw), sh = Math.min(vh - sy, rh * vh);
      if (sw < 8 || sh < 8) return null;
      const scale = Math.min(1, maxSide / Math.max(sw, sh));
      const c = document.createElement('canvas');
      c.width = Math.max(8, Math.round(sw * scale));
      c.height = Math.max(8, Math.round(sh * scale));
      c.getContext('2d').drawImage(v, sx, sy, sw, sh, 0, 0, c.width, c.height);
      const url = c.toDataURL('image/jpeg', quality);
      return { url, b64: url.slice(url.indexOf(',') + 1) };
    },

    async loop(gen) {
      let backoff = 0;
      while (gen === this.gen && this.running) {
        if (!this.live || this.sheet.open || document.hidden) {
          await sleep(250);
          continue;
        }
        const frame = this.grab(null, 640, 0.7);
        if (!frame) { await sleep(200); continue; }
        const t0 = performance.now();
        this.inflight = true;
        try {
          const r = await this.api('POST', '/api/client/vision/detect', {
            image_b64: frame.b64, mime: 'image/jpeg', score_threshold: this.threshold, max_detections: 30,
          });
          if (gen !== this.gen) break;
          this.detections = (r.detections || []).map((d, i) => ({ ...d, key: i + ':' + d.label }));
          this.source = r.source || '';
          this.lastMs = Math.round(performance.now() - t0);
          this.fps = this.lastMs ? Math.min(30, 1000 / (this.lastMs + 120)) : 0;
          this.error = '';
          backoff = 0;
        } catch (e) {
          if (gen !== this.gen) break;
          this.error = e.message;
          backoff = Math.min(5000, backoff ? backoff * 2 : 1000);
        } finally {
          this.inflight = false;
        }
        await sleep(120 + backoff);
      }
    },

    frameStyle() {
      const ratio = this.videoW / this.videoH;
      return `aspect-ratio:${this.videoW}/${this.videoH};width:min(100%, calc(68vh * ${ratio.toFixed(4)}))`;
    },

    boxStyle(d) {
      const [x, y, w, h] = d.box;
      return `left:${x * 100}%;top:${y * 100}%;width:${w * 100}%;height:${h * 100}%`;
    },

    // ------------------------------------------------------------------ tap → analyze

    openRegion(d) {
      let region = [0, 0, 1, 1];
      let label = '';
      if (d) {
        const [x, y, w, h] = d.box;
        const px = w * 0.08, py = h * 0.08;
        region = [Math.max(0, x - px), Math.max(0, y - py), Math.min(1, w + 2 * px), Math.min(1, h + 2 * py)];
        label = d.label;
      }
      let shot = null;
      for (const [side, q] of [[1280, 0.85], [1024, 0.8], [800, 0.75], [640, 0.7]]) {
        shot = this.grab(region, side, q);
        if (!shot || shot.b64.length <= MAX_REMOTE_B64) break;
      }
      if (!shot) { this.error = 'No camera frame yet.'; return; }
      this.sheet.open = true;
      this.sheet.label = label;
      this.sheet.crop = shot.url;
      this.sheet.b64 = shot.b64;
      this.sheet.result = null;
      this.sheet.error = '';
      this.sheet.prompt = '';
    },

    closeSheet() {
      this.sheet.open = false;
      this.sheet.busy = false;
      this.sheet.b64 = '';
    },

    setMode(m) {
      this.sheet.mode = m;
      try { localStorage.setItem('mtrxai_camera_mode', m); } catch (_) {}
    },

    setModel(m) {
      this.sheet.model = m;
      try { localStorage.setItem('mtrxai_camera_model', m); } catch (_) {}
    },

    modeNeedsLlm() { return this.sheet.mode !== 'ocr'; },

    async analyze() {
      if (this.sheet.busy || !this.sheet.b64) return;
      this.sheet.busy = true;
      this.sheet.error = '';
      this.sheet.result = null;
      try {
        const body = { image_b64: this.sheet.b64, mime: 'image/jpeg', mode: this.sheet.mode };
        if (this.sheet.label) body.label = this.sheet.label;
        if (this.sheet.prompt.trim()) body.prompt = this.sheet.prompt.trim();
        if (this.sheet.model && this.modeNeedsLlm()) body.model = this.sheet.model;
        this.sheet.result = await this.api('POST', '/api/client/vision/analyze', body);
      } catch (e) {
        this.sheet.error = e.message;
      } finally {
        this.sheet.busy = false;
      }
    },

    resultText() {
      const r = this.sheet.result;
      if (!r) return '';
      return [r.answer, r.ocr && r.ocr.text].filter(Boolean).join('\n\n');
    },

    // Model answers are Markdown: render them sanitized, or as plain text if the libs did not load.
    renderMd(text) {
      try {
        if (window.marked && window.DOMPurify) {
          return DOMPurify.sanitize(marked.parse(text || '', { breaks: true, gfm: true }));
        }
      } catch (_) {}
      const d = document.createElement('div');
      d.textContent = text || '';
      return d.innerHTML.replace(/\n/g, '<br>');
    },

    async copy(text) {
      try { await navigator.clipboard.writeText(text || ''); } catch (_) {}
    },

    async speak(text) {
      text = (text || '').replace(/[*_`#>]/g, '').trim().slice(0, 1500);
      if (!text) return;
      try {
        const d = await this.api('POST', '/api/client/speech/synthesize', { text });
        new Audio('data:' + (d.mime || 'audio/mpeg') + ';base64,' + d.audio_b64).play().catch(() => {});
      } catch (_) {
        if (window.speechSynthesis) {
          const u = new SpeechSynthesisUtterance(text);
          u.lang = navigator.language || 'en-US';
          window.speechSynthesis.speak(u);
        }
      }
    },

    // ------------------------------------------------------------------ settings (this peer)

    async openSettings() {
      this.showSettings = !this.showSettings;
      if (!this.showSettings) return;
      this.settingsMsg = '';
      try {
        const cfg = await this.api('GET', '/api/client/agent/config');
        this.vcfg = JSON.parse(JSON.stringify(cfg.vision || {}));
        this.vcfg.endpoint = this.vcfg.endpoint || { url: '' };
        this.vcfg.chat_model = this.vcfg.chat_model || '';
        this.vcfg.text_model = this.vcfg.text_model || '';
      } catch (e) {
        this.settingsMsg = e.message;
      }
    },

    async saveSettings() {
      if (!this.vcfg) return;
      this.settingsMsg = '';
      try {
        const v = JSON.parse(JSON.stringify(this.vcfg));
        v.score_threshold = parseFloat(v.score_threshold) || 0.5;
        v.threads = parseInt(v.threads, 10) || 0;
        await this.api('PUT', '/api/client/agent/config', { vision: v });
        this.settingsMsg = 'Saved.';
        await this.refreshStatus();
      } catch (e) {
        this.settingsMsg = e.message;
      }
    },

    async prepare() {
      this.preparing = true;
      this.settingsMsg = 'Downloading ONNX Runtime and models (about 50 MB)…';
      try {
        await this.api('POST', '/api/client/vision/prepare');
        this.settingsMsg = 'Engines ready.';
        await this.refreshStatus();
      } catch (e) {
        this.settingsMsg = e.message;
      } finally {
        this.preparing = false;
      }
    },

    engineSummary() {
      const s = this.status;
      if (!s) return this.statusError || 'Loading…';
      if (s.endpoint) return 'External vision endpoint';
      const e = s.engine || {};
      if (s.local_available) {
        const ready = e.detect && e.detect.downloaded && e.ocr && e.ocr.downloaded;
        return ready ? 'Engines on this peer: ready' : 'Engines on this peer: downloaded on first use';
      }
      const r = (s.paired_remotes || [])[0];
      if (r && s.use_paired_remotes) return 'Inference on ' + r.name + ' (paired)';
      return this.mobile ? 'Pair a desktop (Agents → Pair desktop) to run vision' : 'Vision engines are not available on this peer';
    },
  };
}
