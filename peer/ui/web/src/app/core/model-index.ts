import { ModelEntry, PeerStatus } from './types';
import { displayClusterName } from './format';

export interface ModelOrigin {
  kind: 'local' | 'cluster' | 'swarm' | 'network';
  id: string;
  label: string;
  short: string;
  remote: boolean;
}

export interface UnifiedModel {
  name: string;
  model: ModelEntry;
  localModel: ModelEntry | null;
  networkModel: ModelEntry | null;
  origins: ModelOrigin[];
  visible: boolean;
}

const HOSTED = new Set(['openai', 'custom', 'customendpoint']);

/** Merges local and network model lists into one entry per model name, with where it comes from. */
export function unifiedModels(s: PeerStatus | null): UnifiedModel[] {
  if (!s) return [];
  const hidden = new Set(s.hidden_models ?? []);
  const byName = new Map<string, Omit<UnifiedModel, 'model' | 'visible'>>();
  const ensure = (name: string) => {
    let e = byName.get(name);
    if (!e) { e = { name, localModel: null, networkModel: null, origins: [] }; byName.set(name, e); }
    return e;
  };
  for (const m of s.local_models ?? []) {
    if (!m?.name) continue;
    const e = ensure(m.name);
    e.localModel = m;
    const srv = (s.llm_servers ?? []).find((x) => String(x.id) === String(m._source_server ?? ''));
    const kind = (srv?.kind || m._source_kind || 'local').toLowerCase();
    const short = srv?.label || srv?.kind || m._source_kind || 'Local';
    e.origins.push({ kind: 'local', id: String(m._source_server || 'local'), label: 'This peer · ' + short, short, remote: HOSTED.has(kind) });
  }
  for (const m of s.network_models ?? []) {
    if (!m?.name) continue;
    const e = ensure(m.name);
    e.networkModel = m;
    let added = false;
    for (const c of m._clusters ?? []) {
      const cfg = (s.clusters ?? []).find((r) => r.cluster_id === c.cluster_id);
      const label = displayClusterName(cfg?.name) || c.cluster_id?.slice(0, 8) || 'cluster';
      e.origins.push({ kind: 'cluster', id: c.cluster_id, label: 'Cluster · ' + label, short: label, remote: true });
      added = true;
    }
    for (const w of m._swarms ?? []) {
      const cfg = (s.swarms ?? []).find((r) => r.swarm_id === w.swarm_id);
      const label = cfg?.name || w.swarm_id?.slice(0, 8) || 'swarm';
      e.origins.push({ kind: 'swarm', id: w.swarm_id, label: 'Swarm · ' + label, short: label, remote: true });
      added = true;
    }
    if (!added) e.origins.push({ kind: 'network', id: 'network', label: 'Network', short: 'Network', remote: true });
  }
  return [...byName.values()]
    .map((e) => {
      const seen = new Set<string>();
      const origins = e.origins.filter((o) => { const k = o.kind + ':' + o.id; if (seen.has(k)) return false; seen.add(k); return true; });
      return { ...e, origins, model: (e.localModel || e.networkModel)!, visible: !hidden.has(e.name) };
    })
    .sort((a, b) => a.name.localeCompare(b.name));
}

function normalize(v: string) {
  return v.toLowerCase().replace(/[\s:_.\-/]+/g, '');
}

export function modelSearchBlob(m: ModelEntry | null | undefined): string {
  if (!m) return '';
  const d = m.details || {};
  return [m.name, m.model, m.description, m._source_kind, d.display_name, d.family, (d.families || []).join(' '), d.parameter_size, d.quantization_level, d.parent_model]
    .filter(Boolean).join(' ').toLowerCase();
}

/** Token match that also ignores separators, so "llama3 8b" finds "llama3:8b". */
export function modelMatches(m: ModelEntry | null | undefined, query: string): boolean {
  const q = (query || '').trim().toLowerCase();
  if (!q) return true;
  const blob = modelSearchBlob(m);
  const nb = normalize(blob);
  return q.split(/\s+/).filter(Boolean).every((t) => blob.includes(t) || (normalize(t).length > 0 && nb.includes(normalize(t))));
}

export function capabilities(m?: ModelEntry | null): string[] {
  const caps = m?._show_info?.capabilities;
  return Array.isArray(caps) ? caps.filter((c) => typeof c === 'string') : [];
}

/** The model accepts images: Ollama lists it as a capability, icell and custom servers as a flag. */
function acceptsImages(m?: ModelEntry | null): boolean {
  return (m?.vision ?? m?._status?.vision) === true || capabilities(m).includes('vision');
}

export function capabilityBadge(m?: ModelEntry | null): string {
  const caps = capabilities(m);
  if (caps.includes('embedding') && !caps.includes('completion')) return 'embedding';
  if (acceptsImages(m)) return 'vision';
  if (!caps.length) return '';
  if (caps.includes('completion')) return 'generate';
  return caps[0];
}

export function runtimeBadge(m?: ModelEntry | null): string {
  const s = m?._status;
  if (!s?.loaded) return '';
  const gpu = s.gpu_pct ?? 0;
  const cpu = s.cpu_pct ?? 0;
  if (s.processor === 'gpu' || gpu === 100) return `GPU ${gpu}%`;
  if (s.processor === 'cpu' || gpu === 0) return `CPU ${cpu}%`;
  return `GPU ${gpu}% · CPU ${cpu}%`;
}

export function supportsLoad(m?: ModelEntry | null): boolean {
  const caps = capabilities(m);
  return !caps.length || caps.includes('completion') || caps.includes('embedding');
}

export function canManageLocally(m?: ModelEntry | null): boolean {
  return m?._source_kind === 'ollama' || m?._source_kind === 'inference-cell';
}

export function peerSummary(m: ModelEntry): string {
  const peers = m._peer_count ?? (m._peers?.length ?? 1);
  const loaded = m._loaded_count ?? 0;
  if (loaded > 0) return `${loaded}/${peers} peers loaded`;
  return `${peers} peer${peers === 1 ? '' : 's'}`;
}
