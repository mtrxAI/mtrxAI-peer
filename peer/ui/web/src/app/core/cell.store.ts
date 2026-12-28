import { Injectable, inject, signal } from '@angular/core';
import { errMsg, get, post } from './api';
import { StatusStore } from './status.store';

/** A container runtime installed on this computer. */
export interface ContainerRuntime { id: string; path?: string | null; version?: string | null; error?: string | null; }

/** `GET /api/client/containers`. */
export interface Containers {
  supported: boolean;
  runtimes: ContainerRuntime[];
  /** Id of the runtime used when nothing else is asked for. */
  default: string | null;
  container_engine: string;
  custom_path: string | null;
}

/** `GET /api/client/llm/cell`: the inference cell this peer runs in a container. */
export interface CellStatus {
  supported: boolean;
  gpu_available: boolean;
  job: { running: boolean; message: string; error?: string | null };
  cell: { server_id: string; container: string; image: string; gpu: boolean; runtime: string; state: string } | null;
}

const NAMES: Record<string, string> = { docker: 'Docker', podman: 'Podman', nerdctl: 'nerdctl (containerd)', custom: 'Custom' };
export const runtimeName = (id?: string | null) => NAMES[id ?? ''] ?? id ?? '';
export const runtimeLabel = (r: ContainerRuntime) =>
  runtimeName(r.id) + (r.version ? ' ' + r.version : '') + (r.error ? ' (not available)' : '');

@Injectable({ providedIn: 'root' })
export class CellStore {
  private status = inject(StatusStore);
  readonly info = signal<CellStatus | null>(null);
  readonly error = signal('');
  private timer: ReturnType<typeof setTimeout> | null = null;

  /** Reads the state, and follows it while a cell is starting. */
  async refresh() {
    if (this.timer) clearTimeout(this.timer);
    this.timer = null;
    const wasRunning = this.info()?.job.running;
    try {
      const d = await get<CellStatus>('/api/client/llm/cell');
      this.info.set(d);
      if (d.job.running) this.error.set('');
      else if (wasRunning) {
        this.error.set(d.job.error ?? '');
        await this.status.refresh();
      }
    } catch (e) {
      // The peer may be restarting: keep following a start that was running.
      if (!wasRunning) this.error.set(errMsg(e));
    }
    if (this.info()?.job.running && !this.timer) this.timer = setTimeout(() => void this.refresh(), 1500);
  }

  async run(runtime: string, gpu: boolean) { await this.act('/api/client/llm/cell', { runtime, gpu }); }
  async start() { await this.act('/api/client/llm/cell/start'); }
  async stop() {
    await this.act('/api/client/llm/cell/stop');
    await this.status.refresh();
  }

  private async act(path: string, body?: unknown) {
    await post(path, body);
    this.error.set('');
    await this.refresh();
  }
}
