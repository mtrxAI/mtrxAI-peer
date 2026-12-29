import { Component, ElementRef, OnDestroy, OnInit, computed, inject, signal, viewChild } from '@angular/core';
import { FormsModule } from '@angular/forms';
import { RouterLink } from '@angular/router';
import { BreakpointObserver } from '@angular/cdk/layout';
import { toSignal } from '@angular/core/rxjs-interop';
import { map } from 'rxjs';
import { MatButtonModule } from '@angular/material/button';
import { MatIconModule } from '@angular/material/icon';
import { MatSliderModule } from '@angular/material/slider';
import { MatSlideToggleModule } from '@angular/material/slide-toggle';
import { MatFormFieldModule } from '@angular/material/form-field';
import { MatInputModule } from '@angular/material/input';
import { MatSelectModule } from '@angular/material/select';
import { MatButtonToggleModule } from '@angular/material/button-toggle';
import { MatProgressBarModule } from '@angular/material/progress-bar';
import { MatTooltipModule } from '@angular/material/tooltip';
import { PageHeader } from '../../shared/page-header';
import { Pill } from '../../shared/pill';
import { MarkdownPipe, markdownToText } from '../../shared/markdown';
import { Notify } from '../../core/notify';
import { api, enc, errMsg } from '../../core/api';
import { ChatModel } from '../../core/types';
import { MOBILE_SURFACE } from '../../core/surface';

interface Detection { label: string; score: number; box: [number, number, number, number]; key: string; }
interface VisionStatus {
  local_available?: boolean; use_paired_remotes?: boolean; endpoint?: string | null;
  paired_remotes?: { remote_id: string; name: string }[];
  /** The paired device that runs everything, when the user picked one. */
  run_on_remote?: string | null;
  /** Places outside the user's devices that may receive frames. */
  where?: { private_peers: boolean; cloud: boolean; networks: unknown[] };
  engine?: { detect?: { downloaded?: boolean }; ocr?: { downloaded?: boolean }; detect_models?: { id: string; name: string }[] };
}
interface AnalyzeResult { answer?: string; model?: string; ocr?: { text?: string }; elapsed_ms?: number; source?: string; }

export const CAMERA_MODES = [
  { id: 'ocr_llm', label: 'Read + ask AI', hint: 'OCR, then a vision model gets the image and the text', icon: 'document_scanner' },
  { id: 'ocr', label: 'Read text', hint: 'OCR only', icon: 'text_fields' },
  { id: 'llm', label: 'Ask AI', hint: 'A vision model looks at the image', icon: 'visibility' },
  { id: 'ocr_text_llm', label: 'Read, ask AI (text)', hint: 'OCR, then any chat model gets only the text', icon: 'notes' },
];
/** Phones in either orientation, also when the dashboard is opened in a mobile browser. */
const PHONE_QUERY = '(max-width: 720px), (max-height: 500px) and (pointer: coarse)';
const MAX_REMOTE_B64 = 700 * 1024;
const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));

/** Live object detection on the camera feed; tap a box for OCR or a question to a vision model. */
@Component({
  selector: 'app-camera',
  imports: [FormsModule, RouterLink, MarkdownPipe, MatButtonModule, MatIconModule, MatSliderModule, MatSlideToggleModule, MatFormFieldModule, MatInputModule,
    MatSelectModule, MatButtonToggleModule, MatProgressBarModule, MatTooltipModule, PageHeader, Pill],
  templateUrl: './camera.html',
  styleUrl: './camera.scss',
  host: { '(window:resize)': 'measure()', '(document:keydown.escape)': 'onEscape()' },
})
export class CameraPage implements OnInit, OnDestroy {
  private notify = inject(Notify);
  readonly mobile = MOBILE_SURFACE;
  readonly modes = CAMERA_MODES;
  readonly video = viewChild<ElementRef<HTMLVideoElement>>('video');
  readonly status = signal<VisionStatus | null>(null);
  readonly statusError = signal('');
  readonly models = signal<ChatModel[]>([]);
  readonly running = signal(false);
  readonly starting = signal(false);
  readonly live = signal(true);
  readonly threshold = signal(this.loadThreshold());
  readonly detections = signal<Detection[]>([]);
  readonly lastMs = signal(0);
  readonly fps = signal(0);
  readonly source = signal('');
  readonly error = signal('');
  readonly videoW = signal(16);
  readonly videoH = signal(9);
  /** On phones the running camera covers the whole screen and its controls float over the video. */
  private readonly phone = toSignal(inject(BreakpointObserver).observe(PHONE_QUERY).pipe(map((r) => r.matches)), { initialValue: false });
  readonly compact = computed(() => this.mobile || this.phone());
  readonly immersive = computed(() => this.compact() && (this.running() || this.starting()));
  readonly menuOpen = signal(false);
  /** Fill crops the video to the screen; otherwise the whole frame is shown with black bars. */
  readonly fill = signal(localStorage.getItem('mtrxai_camera_fill') !== '0');
  private readonly screen = signal({ w: window.innerWidth, h: window.innerHeight });
  private facing: 'environment' | 'user' = 'environment';
  private stream: MediaStream | null = null;
  private gen = 0;

  // analysis sheet
  readonly sheetOpen = signal(false);
  readonly crop = signal('');
  readonly label = signal('');
  private b64 = '';
  mode = localStorage.getItem('mtrxai_camera_mode') || 'ocr_llm';
  model = localStorage.getItem('mtrxai_camera_model') || '';
  prompt = '';
  readonly busy = signal(false);
  readonly result = signal<AnalyzeResult | null>(null);
  readonly sheetError = signal('');

  /** The user's paired computers, when the camera may use them. */
  readonly devices = computed(() => { const s = this.status(); return s?.use_paired_remotes ? s.paired_remotes ?? [] : []; });
  readonly runOn = computed(() => this.status()?.run_on_remote ?? '');
  readonly savingRunOn = signal(false);

  readonly engineSummary = computed(() => {
    const s = this.status();
    if (!s) return { text: this.statusError() || 'Checking engines…', tone: 'neutral' as const };
    const picked = this.devices().find((d) => d.remote_id === s.run_on_remote);
    if (picked) return { text: 'Runs on ' + picked.name + ' (paired)', tone: 'info' as const };
    if (s.endpoint) return { text: 'External vision endpoint', tone: 'info' as const };
    if (s.local_available) {
      const ready = s.engine?.detect?.downloaded && s.engine?.ocr?.downloaded;
      return { text: ready ? 'Engines ready on this peer' : 'Engines download on first use', tone: ready ? 'good' as const : 'info' as const };
    }
    const r = s.paired_remotes?.[0];
    if (r && s.use_paired_remotes) return { text: 'Runs on ' + r.name + ' (paired)', tone: 'info' as const };
    const n = s.where?.networks.length ?? 0;
    if (n) return { text: 'Runs on peers of ' + (n === 1 ? 'a private network' : n + ' private networks'), tone: 'info' as const };
    return { text: this.mobile ? 'Pair a desktop to run vision' : 'Vision engines not available here', tone: 'warn' as const };
  });
  readonly privacyNote = computed(() => {
    const w = this.status()?.where;
    const also = [w?.private_peers ? 'peers in the private networks you ticked' : '', w?.cloud ? 'cloud services' : ''].filter(Boolean).join(' and ');
    return 'Frames are processed in memory and never stored by mtrxAI. ' + (also ? 'You allowed ' + also + ' to receive them.' : 'They only go to your own devices.');
  });
  readonly frameRatio = computed(() => this.videoW() / this.videoH());
  readonly frameWidth = computed(() => {
    const ratio = this.frameRatio();
    if (!this.immersive()) return `min(100%, calc(66vh * ${ratio.toFixed(4)}))`;
    const { w, h } = this.screen();
    return (this.fill() ? Math.max(w, h * ratio) : Math.min(w, h * ratio)) + 'px';
  });
  /** Part of the video that is on screen, as [x, y, w, h] fractions of the frame. */
  private readonly visible = computed<[number, number, number, number]>(() => {
    if (!this.immersive() || !this.fill()) return [0, 0, 1, 1];
    const { w, h } = this.screen();
    const fw = Math.max(w, h * this.frameRatio());
    const vw = Math.min(1, w / fw), vh = Math.min(1, h / (fw / this.frameRatio()));
    return [(1 - vw) / 2, (1 - vh) / 2, vw, vh];
  });
  readonly needsLlm = () => this.mode !== 'ocr';
  readonly visionModels = computed(() => this.models());

  private onVisibility = () => { if (document.hidden && this.running()) this.stop(); };

  async ngOnInit() {
    document.addEventListener('visibilitychange', this.onVisibility);
    await this.refreshStatus();
  }

  ngOnDestroy() {
    document.removeEventListener('visibilitychange', this.onVisibility);
    this.stop();
  }

  measure() { this.screen.set({ w: window.innerWidth, h: window.innerHeight }); }

  onEscape() {
    if (this.menuOpen()) this.menuOpen.set(false);
    else if (this.sheetOpen()) this.closeSheet();
  }

  /** The stream swaps width and height when the phone is rotated. */
  videoResized() {
    const v = this.video()?.nativeElement;
    if (!v?.videoWidth) return;
    this.videoW.set(v.videoWidth);
    this.videoH.set(v.videoHeight);
  }

  toggleFill() {
    this.fill.update((v) => !v);
    localStorage.setItem('mtrxai_camera_fill', this.fill() ? '1' : '0');
  }

  private loadThreshold() {
    const t = parseFloat(localStorage.getItem('mtrxai_camera_threshold') || '');
    return t >= 0.05 && t <= 0.99 ? t : 0.5;
  }

  async refreshStatus() {
    try {
      this.status.set(await api<VisionStatus>('GET', '/api/client/vision/status'));
      this.statusError.set('');
    } catch (e) { this.statusError.set(errMsg(e)); }
    let list: ChatModel[] = [];
    try {
      const s = this.status();
      const device = this.runOn() || (s?.local_available ? '' : this.devices()[0]?.remote_id);
      if (device) {
        const d = await api<{ models: ChatModel[] }>('POST', '/api/client/agent/remotes/' + enc(device) + '/call', { method: 'GET', path: '/api/client/chat/models?data=camera', body: null });
        list = d?.models ?? [];
      } else {
        list = (await api<{ models: ChatModel[] }>('GET', '/api/client/chat/models?data=camera')).models ?? [];
      }
    } catch { /* ignore */ }
    this.models.set(list);
    // A model of another device: go back to automatic instead of an empty choice.
    if (list.length && this.model && !list.some((m) => m.name === this.model)) this.setModel('');
  }

  async start() {
    if (this.running() || this.starting()) return;
    this.error.set('');
    if (!navigator.mediaDevices?.getUserMedia) { this.error.set('Camera not available in this browser (it needs HTTPS or the mtrxAI app).'); return; }
    this.measure();
    this.starting.set(true);
    // stop() bumps gen: closing the page or the camera while it opens must not leave it on.
    const gen = ++this.gen;
    try {
      const stream = await navigator.mediaDevices.getUserMedia({ video: { facingMode: this.facing, width: { ideal: 1280 }, height: { ideal: 720 } }, audio: false });
      if (gen !== this.gen) { stream.getTracks().forEach((t) => t.stop()); return; }
      this.stream = stream;
      const v = this.video()!.nativeElement;
      v.srcObject = this.stream;
      await v.play().catch(() => undefined);
      await new Promise<void>((res) => { if (v.videoWidth) return res(); v.onloadedmetadata = () => res(); setTimeout(res, 2000); });
      if (gen !== this.gen) return;
      this.videoW.set(v.videoWidth || 16);
      this.videoH.set(v.videoHeight || 9);
      this.running.set(true);
      this.detections.set([]);
      void this.loop(gen);
    } catch (e) {
      if (gen !== this.gen) return;
      this.error.set('Cannot open the camera: ' + errMsg(e));
      this.stop();
    } finally {
      if (gen === this.gen) this.starting.set(false);
    }
  }

  stop() {
    this.gen++;
    this.running.set(false);
    this.starting.set(false);
    this.menuOpen.set(false);
    this.stream?.getTracks().forEach((t) => t.stop());
    this.stream = null;
    const v = this.video()?.nativeElement;
    if (v) v.srcObject = null;
    this.detections.set([]);
  }

  async flip() {
    this.facing = this.facing === 'environment' ? 'user' : 'environment';
    if (this.running()) { this.stop(); await this.start(); }
  }

  toggleLive() {
    this.live.update((v) => !v);
    if (!this.live()) this.detections.set([]);
  }

  setThreshold(v: number) {
    this.threshold.set(Math.min(0.95, Math.max(0.1, v || 0.5)));
    localStorage.setItem('mtrxai_camera_threshold', String(this.threshold()));
  }

  private grab(region: number[] | null, maxSide: number, quality: number) {
    const v = this.video()?.nativeElement;
    if (!v) return null;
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
    c.getContext('2d')!.drawImage(v, sx, sy, sw, sh, 0, 0, c.width, c.height);
    const url = c.toDataURL('image/jpeg', quality);
    return { url, b64: url.slice(url.indexOf(',') + 1) };
  }

  private async loop(gen: number) {
    let backoff = 0;
    while (gen === this.gen && this.running()) {
      if (!this.live() || this.sheetOpen() || document.hidden) { await sleep(250); continue; }
      const frame = this.grab(null, 640, 0.7);
      if (!frame) { await sleep(200); continue; }
      const t0 = performance.now();
      try {
        const r = await api<{ detections: Omit<Detection, 'key'>[]; source?: string }>('POST', '/api/client/vision/detect',
          { image_b64: frame.b64, mime: 'image/jpeg', score_threshold: this.threshold(), max_detections: 30 });
        if (gen !== this.gen) break;
        this.detections.set((r.detections ?? []).map((d, i) => ({ ...d, key: i + ':' + d.label })));
        this.source.set(r.source || '');
        const ms = Math.round(performance.now() - t0);
        this.lastMs.set(ms);
        this.fps.set(ms ? Math.min(30, 1000 / (ms + 120)) : 0);
        this.error.set('');
        backoff = 0;
      } catch (e) {
        if (gen !== this.gen) break;
        this.error.set(errMsg(e));
        backoff = Math.min(5000, backoff ? backoff * 2 : 1000);
      }
      await sleep(120 + backoff);
    }
  }

  boxStyle(d: Detection) {
    const [x, y, w, h] = d.box;
    return { left: x * 100 + '%', top: y * 100 + '%', width: w * 100 + '%', height: h * 100 + '%' };
  }

  /** Keeps the label readable when its box starts outside the visible part of the video. */
  tagStyle(d: Detection) {
    const [x, y, w, h] = d.box;
    const [vx, vy, , vh] = this.visible();
    const above = y - vy > vh * 0.04;
    return {
      left: x < vx && w > 0 ? ((vx - x) / w) * 100 + '%' : '-2px',
      top: above ? '-22px' : y < vy && h > 0 ? ((vy - y) / h) * 100 + '%' : '0',
    };
  }

  openRegion(d: Detection | null) {
    this.menuOpen.set(false);
    // Without a box, analyze what is on screen.
    let region: number[] = this.visible();
    if (d) {
      const [x, y, w, h] = d.box;
      const px = w * 0.08, py = h * 0.08;
      region = [Math.max(0, x - px), Math.max(0, y - py), Math.min(1, w + 2 * px), Math.min(1, h + 2 * py)];
    }
    let shot: { url: string; b64: string } | null = null;
    for (const [side, q] of [[1280, 0.85], [1024, 0.8], [800, 0.75], [640, 0.7]]) {
      shot = this.grab(region, side, q);
      if (!shot || shot.b64.length <= MAX_REMOTE_B64) break;
    }
    if (!shot) { this.error.set('No camera frame yet.'); return; }
    this.label.set(d?.label ?? '');
    this.crop.set(shot.url);
    this.b64 = shot.b64;
    this.result.set(null);
    this.sheetError.set('');
    this.prompt = '';
    this.sheetOpen.set(true);
  }

  closeSheet() {
    this.sheetOpen.set(false);
    this.busy.set(false);
    this.b64 = '';
  }

  setMode(m: string) { this.mode = m; localStorage.setItem('mtrxai_camera_mode', m); }

  /** Saved on this device (same choice as Settings, Where it runs). */
  async setRunOn(id: string) {
    this.savingRunOn.set(true);
    await this.notify.run(async () => {
      const cfg = await api<{ vision: Record<string, unknown> }>('GET', '/api/client/agent/config');
      await api('PUT', '/api/client/agent/config', { vision: { ...cfg.vision, run_on_remote: id } });
    }, 'Saved');
    await this.refreshStatus();
    this.savingRunOn.set(false);
  }

  setModel(m: string) { this.model = m; localStorage.setItem('mtrxai_camera_model', m); }

  async analyze() {
    if (this.busy() || !this.b64) return;
    this.busy.set(true);
    this.sheetError.set('');
    this.result.set(null);
    try {
      const body: Record<string, unknown> = { image_b64: this.b64, mime: 'image/jpeg', mode: this.mode };
      if (this.label()) body['label'] = this.label();
      if (this.prompt.trim()) body['prompt'] = this.prompt.trim();
      if (this.model && this.needsLlm()) body['model'] = this.model;
      this.result.set(await api<AnalyzeResult>('POST', '/api/client/vision/analyze', body));
    } catch (e) {
      this.sheetError.set(errMsg(e));
    } finally {
      this.busy.set(false);
    }
  }

  copyResult() {
    const r = this.result();
    void this.notify.copy([r?.answer, r?.ocr?.text].filter(Boolean).join('\n\n'), 'Copied');
  }

  async speak() {
    const r = this.result();
    const text = (r?.answer ? markdownToText(r.answer) : r?.ocr?.text || '').trim().slice(0, 1500);
    if (!text) return;
    try {
      const d = await api<{ mime?: string; audio_b64: string }>('POST', '/api/client/speech/synthesize', { text });
      void new Audio('data:' + (d.mime || 'audio/mpeg') + ';base64,' + d.audio_b64).play().catch(() => undefined);
    } catch {
      if (window.speechSynthesis) { const u = new SpeechSynthesisUtterance(text); u.lang = navigator.language || 'en-US'; window.speechSynthesis.speak(u); }
    }
  }

  pct = (v: number) => Math.round(v * 100) + "%";

  modelLabel(m: ChatModel) { return m.name + (m.vision ? ' (vision)' : '') + (m.location === 'remote' ? ' · remote' : ''); }
}
