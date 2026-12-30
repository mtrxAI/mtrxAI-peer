import { Component, inject, signal } from '@angular/core';
import { FormsModule } from '@angular/forms';
import { RouterLink } from '@angular/router';
import { MatButtonModule } from '@angular/material/button';
import { MatCardModule } from '@angular/material/card';
import { MatCheckboxModule } from '@angular/material/checkbox';
import { MatFormFieldModule } from '@angular/material/form-field';
import { MatIconModule } from '@angular/material/icon';
import { MatProgressBarModule } from '@angular/material/progress-bar';
import { MatSelectModule } from '@angular/material/select';
import { MatSlideToggleModule } from '@angular/material/slide-toggle';
import { errMsg, get, put } from '../../core/api';
import { Notify } from '../../core/notify';
import { StatusStore } from '../../core/status.store';
import { Pill } from '../../shared/pill';

interface NetworkRef { kind: 'cluster' | 'swarm'; id: string; }
interface Network extends NetworkRef { name: string; private: boolean; }
interface Policy {
  camera: { private_peers: boolean; cloud: boolean };
  voice: { private_peers: boolean; cloud: boolean };
  text: { private_peers: boolean; public_peers: boolean; cloud: boolean };
  trusted_networks: NetworkRef[];
  share: { vision_detect: boolean; vision_ocr: boolean; speech_stt: boolean; speech_tts: boolean; networks: NetworkRef[] };
}
interface Remote { remote_id: string; name: string; }
interface Config {
  inference: Policy;
  speech: { share_with_swarm: boolean; use_paired_remotes: boolean } & Record<string, unknown>;
  vision: { use_paired_remotes: boolean; run_on_remote?: string | null } & Record<string, unknown>;
  remotes?: Remote[];
}
interface Overview {
  networks: Network[];
  offered: { task: string; peers?: number }[];
  can_serve: Record<string, boolean>;
  cloud_endpoints: { stt: boolean; tts: boolean; vision: boolean };
  paired_remotes: number;
}
type ShareKey = 'vision_detect' | 'vision_ocr' | 'speech_stt' | 'speech_tts';

/** Engines a peer can offer, with the name they are announced under. */
const SHARES: { key: ShareKey; task: string; label: string }[] = [
  { key: 'vision_detect', task: 'mtrxai/vision-detect', label: 'Object detection' },
  { key: 'vision_ocr', task: 'mtrxai/vision-ocr', label: 'Text reading (OCR)' },
  { key: 'speech_stt', task: 'mtrxai/speech-stt', label: 'Speech to text' },
  { key: 'speech_tts', task: 'mtrxai/speech-tts', label: 'Text to speech' },
];

/** Which places may process camera, voice and text, and which engines other peers may use. */
@Component({
  selector: 'app-where-it-runs',
  imports: [FormsModule, RouterLink, MatButtonModule, MatCardModule, MatCheckboxModule, MatFormFieldModule, MatIconModule, MatProgressBarModule, MatSelectModule,
    MatSlideToggleModule, Pill],
  templateUrl: './where-it-runs.html',
  styleUrl: './settings.scss',
})
export class WhereItRuns {
  private notify = inject(Notify);
  readonly store = inject(StatusStore);
  readonly shares = SHARES;
  readonly policy = signal<Policy | null>(null);
  readonly info = signal<Overview | null>(null);
  readonly error = signal('');
  readonly saving = signal(false);
  /** This device, as the page calls it. */
  readonly here = this.store.mobile ? 'This phone' : 'This peer';
  readonly remotes = signal<Remote[]>([]);
  speech!: Config['speech'];
  vision!: Config['vision'];
  /** Older switch (voice on every swarm); shown only while it is on. */
  legacyShare = false;
  readonly hadLegacyShare = signal(false);

  constructor() { void this.load(); }

  async load() {
    try {
      const [cfg, info] = await Promise.all([get<Config>('/api/client/agent/config'), get<Overview>('/api/client/agent/inference')]);
      this.apply(cfg);
      this.info.set(info);
      this.error.set('');
    } catch (e) {
      this.error.set(errMsg(e));
    }
  }

  private apply(cfg: Config) {
    this.speech = cfg.speech;
    this.vision = { ...cfg.vision, run_on_remote: cfg.vision.run_on_remote ?? '' };
    this.remotes.set(cfg.remotes ?? []);
    this.legacyShare = !!cfg.speech?.share_with_swarm;
    this.hadLegacyShare.set(this.legacyShare);
    this.policy.set(cfg.inference);
  }

  has(list: NetworkRef[], n: NetworkRef) { return list.some((x) => x.kind === n.kind && x.id === n.id); }

  tick(p: Policy, where: 'trusted' | 'share', n: Network, on: boolean) {
    const rest = (where === 'trusted' ? p.trusted_networks : p.share.networks).filter((x) => !(x.kind === n.kind && x.id === n.id));
    const list = on ? [...rest, { kind: n.kind, id: n.id }] : rest;
    if (where === 'trusted') p.trusted_networks = list; else p.share.networks = list;
  }

  /** A switch that is on but cannot do anything yet. */
  noNetwork(p: Policy) { return (p.camera.private_peers || p.voice.private_peers) && !p.trusted_networks.length; }
  noShareNetwork(p: Policy) { return SHARES.some((s) => p.share[s.key]) && !p.share.networks.length; }

  offeredBy(task: string) { return this.info()?.offered.find((o) => o.task === task)?.peers ?? 0; }
  readonly offeredTasks = () => SHARES.filter((s) => this.offeredBy(s.task) > 0);

  whyNot(key: ShareKey) {
    const c = this.info()?.cloud_endpoints;
    const cloud = key === 'speech_stt' ? c?.stt : key === 'speech_tts' ? c?.tts : c?.vision;
    if (cloud) return 'Uses a cloud service, so it cannot be offered to others.';
    return key.startsWith('speech') ? key === 'speech_stt' ? 'Needs a server in the Voice tab, or an icell with a model that understands speech.' : 'Set a server in the Voice tab first.' : 'The camera engines are not available on this peer.';
  }

  async save() {
    const inference = this.policy();
    if (!inference) return;
    const speech = this.hadLegacyShare() && !this.legacyShare ? { ...this.speech, share_with_swarm: false } : this.speech;
    const body = { inference, speech, vision: this.vision };
    this.saving.set(true);
    await this.notify.run(async () => this.apply(await put<Config>('/api/client/agent/config', body)), 'Saved');
    this.saving.set(false);
  }
}
