import { signal } from '@angular/core';
import { api, errMsg } from './api';

const MAX_SECONDS = 60;
/** Up to this length a recording at 16 kHz also fits a request to a swarm member (480 KB). */
const FULL_RATE_SECONDS = 44;

/** Records the microphone and has this peer (or one it may use) turn the speech into text. */
export class VoiceRecorder {
  readonly recording = signal(false);
  readonly transcribing = signal(false);
  readonly seconds = signal(0);
  readonly error = signal('');
  private recorder: MediaRecorder | null = null;
  private stream: MediaStream | null = null;
  private timer: ReturnType<typeof setInterval> | null = null;
  private chunks: Blob[] = [];
  private done: ((text: string) => void) | null = null;

  /** Starts a recording, or ends the current one; then `done` gets the text. */
  async toggle(done: (text: string) => void) {
    if (this.recording()) { this.stop(); return; }
    this.error.set('');
    if (!navigator.mediaDevices || !('MediaRecorder' in window)) { this.error.set('Voice recording is not supported in this browser.'); return; }
    this.done = done;
    try {
      const stream = await navigator.mediaDevices.getUserMedia({ audio: true });
      this.stream = stream;
      if (!this.done) { this.stop(); return; }
      const prefs = ['audio/webm;codecs=opus', 'audio/ogg;codecs=opus', 'audio/mp4', 'audio/webm'];
      const mimeType = prefs.find((m) => MediaRecorder.isTypeSupported?.(m)) || '';
      const rec = new MediaRecorder(stream, mimeType ? { mimeType, audioBitsPerSecond: 32000 } : undefined);
      this.chunks = [];
      rec.ondataavailable = (e) => { if (e.data?.size) this.chunks.push(e.data); };
      rec.onstop = () => void this.finish(rec.mimeType || mimeType || 'audio/webm');
      rec.start(250);
      this.recorder = rec;
      this.recording.set(true);
      this.seconds.set(0);
      this.timer = setInterval(() => { this.seconds.update((s) => s + 1); if (this.seconds() >= MAX_SECONDS) this.stop(); }, 1000);
    } catch (e) {
      this.stop();
      this.error.set('Microphone unavailable: ' + errMsg(e));
    }
  }

  stop() {
    if (this.timer) clearInterval(this.timer);
    this.timer = null;
    this.recording.set(false);
    try { if (this.recorder && this.recorder.state !== 'inactive') this.recorder.stop(); } catch { /* ignore */ }
    this.stream?.getTracks().forEach((t) => t.stop());
    this.stream = null;
  }

  /** Ends the recording and drops it. */
  cancel() {
    this.done = null;
    this.stop();
  }

  private async finish(mime: string) {
    const blob = new Blob(this.chunks, { type: mime });
    const done = this.done;
    this.chunks = [];
    if (!done) return;
    if (blob.size < 1200) { this.error.set('Recording too short.'); return; }
    this.transcribing.set(true);
    try {
      const audio = await toWav(blob, this.seconds());
      const audio_b64 = await new Promise<string>((res, rej) => {
        const r = new FileReader();
        r.onload = () => res(String(r.result).split(',')[1] || '');
        r.onerror = rej;
        r.readAsDataURL(audio);
      });
      const d = await api<{ text: string }>('POST', '/api/client/speech/transcribe', { audio_b64, mime: audio.type });
      if (this.done !== done) return;
      const text = (d.text || '').trim();
      if (!text) this.error.set('No speech recognised.');
      else done(text);
    } catch (e) {
      this.error.set(errMsg(e));
    } finally {
      this.transcribing.set(false);
    }
  }
}

/** Browsers record WebM or MP4, which llama.cpp (the icell) cannot read; every speech server reads WAV. */
async function toWav(blob: Blob, seconds: number): Promise<Blob> {
  const rate = seconds <= FULL_RATE_SECONDS ? 16000 : 12000;
  try {
    // Decoding also resamples to the rate of the context.
    const sound = await new OfflineAudioContext(1, 1, rate).decodeAudioData(await blob.arrayBuffer());
    return adpcmWav(sound.getChannelData(0), rate);
  } catch {
    return blob;
  }
}

const STEPS = [
  7, 8, 9, 10, 11, 12, 13, 14, 16, 17, 19, 21, 23, 25, 28, 31, 34, 37, 41, 45, 50, 55, 60, 66, 73, 80, 88, 97, 107, 118, 130, 143, 157, 173, 190, 209,
  230, 253, 279, 307, 337, 371, 408, 449, 494, 544, 598, 658, 724, 796, 876, 963, 1060, 1166, 1282, 1411, 1552, 1707, 1878, 2066, 2272, 2499, 2749,
  3024, 3327, 3660, 4026, 4428, 4871, 5358, 5894, 6484, 7132, 7845, 8630, 9493, 10442, 11487, 12635, 13899, 15289, 16818, 18500, 20350, 22385, 24623,
  27086, 29794, 32767,
];
const STEP_CHANGE = [-1, -1, -1, -1, 2, 4, 6, 8];

/** Mono WAV with IMA ADPCM, 4 bits per sample: a quarter of plain PCM, so a minute fits one request. */
export function adpcmWav(samples: Float32Array, rate: number): Blob {
  const BLOCK = 512;
  const PER_BLOCK = (BLOCK - 4) * 2 + 1;
  const HEADER = 60;
  const blocks = Math.ceil(samples.length / PER_BLOCK);
  const out = new DataView(new ArrayBuffer(HEADER + blocks * BLOCK));
  const text = (at: number, s: string) => { for (let i = 0; i < s.length; i++) out.setUint8(at + i, s.charCodeAt(i)); };
  text(0, 'RIFF'); out.setUint32(4, out.byteLength - 8, true); text(8, 'WAVE');
  text(12, 'fmt '); out.setUint32(16, 20, true);
  out.setUint16(20, 0x11, true); out.setUint16(22, 1, true);
  out.setUint32(24, rate, true); out.setUint32(28, Math.round((rate * BLOCK) / PER_BLOCK), true);
  out.setUint16(32, BLOCK, true); out.setUint16(34, 4, true);
  out.setUint16(36, 2, true); out.setUint16(38, PER_BLOCK, true);
  text(40, 'fact'); out.setUint32(44, 4, true); out.setUint32(48, samples.length, true);
  text(52, 'data'); out.setUint32(56, blocks * BLOCK, true);

  const pcm = (i: number) => Math.round(Math.max(-1, Math.min(1, samples[i] ?? 0)) * 32767);
  let index = 0;
  for (let b = 0; b < blocks; b++) {
    const at = HEADER + b * BLOCK;
    let predicted = pcm(b * PER_BLOCK);
    out.setInt16(at, predicted, true);
    out.setUint8(at + 2, index);
    for (let n = 0; n < PER_BLOCK - 1; n++) {
      const step = STEPS[index];
      let diff = pcm(b * PER_BLOCK + 1 + n) - predicted;
      let code = 0;
      if (diff < 0) { code = 8; diff = -diff; }
      let change = step >> 3;
      if (diff >= step) { code |= 4; diff -= step; change += step; }
      if (diff >= step >> 1) { code |= 2; diff -= step >> 1; change += step >> 1; }
      if (diff >= step >> 2) { code |= 1; change += step >> 2; }
      predicted = Math.max(-32768, Math.min(32767, predicted + (code & 8 ? -change : change)));
      index = Math.max(0, Math.min(STEPS.length - 1, index + STEP_CHANGE[code & 7]));
      const byte = at + 4 + (n >> 1);
      out.setUint8(byte, out.getUint8(byte) | (code << (n & 1 ? 4 : 0)));
    }
  }
  return new Blob([out.buffer], { type: 'audio/wav' });
}
