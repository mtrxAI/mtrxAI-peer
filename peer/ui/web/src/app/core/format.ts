// Small pure formatters shared by the pages (kept in line with mtrxAI-common/ui/formatters.js).

export function displayClusterName(name?: string | null): string {
  if (!name || name === '/') return 'Public';
  return name;
}

export function shortId(id?: string | null, n = 8): string {
  if (!id) return '—';
  return id.length <= n + 2 ? id : id.slice(0, n) + '…';
}

export function formatTokens(n?: number | null): string {
  const v = Number(n) || 0;
  if (Math.abs(v) >= 1_000_000_000) return (v / 1_000_000_000).toFixed(1) + 'B';
  if (Math.abs(v) >= 1_000_000) return (v / 1_000_000).toFixed(1) + 'M';
  if (Math.abs(v) >= 1_000) return (v / 1_000).toFixed(1) + 'k';
  return String(Math.round(v));
}

export function formatBytes(n?: number | null): string {
  const v = Number(n) || 0;
  if (v >= 1024 ** 3) return (v / 1024 ** 3).toFixed(1) + ' GB';
  if (v >= 1024 ** 2) return (v / 1024 ** 2).toFixed(1) + ' MB';
  if (v >= 1024) return (v / 1024).toFixed(1) + ' KB';
  return v + ' B';
}

export function formatModelSize(bytes?: number | null): string {
  if (!bytes) return 'Size unknown';
  return formatBytes(bytes);
}

export function formatMb(mb?: number | null): string {
  const v = Number(mb) || 0;
  return v >= 1024 ? (v / 1024).toFixed(1) + ' GB' : Math.round(v) + ' MB';
}

export function formatRate(n?: number | null, digits = 1): string {
  const v = Number(n) || 0;
  if (v >= 1000) return (v / 1000).toFixed(1) + 'k';
  return v.toFixed(digits);
}

export function formatSigned(n?: number | null): string {
  const v = Number(n) || 0;
  return v > 0 ? '+' + v.toLocaleString() : v.toLocaleString();
}

export function formatDuration(secs?: number | null): string {
  const s = Math.max(0, Math.floor(Number(secs) || 0));
  if (s < 60) return s + 's';
  if (s < 3600) return Math.floor(s / 60) + 'm ' + (s % 60) + 's';
  if (s < 86400) return Math.floor(s / 3600) + 'h ' + Math.floor((s % 3600) / 60) + 'm';
  return Math.floor(s / 86400) + 'd ' + Math.floor((s % 86400) / 3600) + 'h';
}

export function formatDateTime(unix?: number | null): string {
  if (!unix) return '—';
  return new Date(unix * 1000).toLocaleString([], { month: 'short', day: 'numeric', hour: '2-digit', minute: '2-digit' });
}

export function formatTime(unix?: number | null, seconds = true): string {
  if (!unix) return '';
  return new Date(unix * 1000).toLocaleTimeString([], seconds ? { hour: '2-digit', minute: '2-digit', second: '2-digit' } : { hour: '2-digit', minute: '2-digit' });
}

export function formatRelative(unix?: number | null): string {
  if (!unix) return '';
  const diff = Date.now() - unix * 1000;
  if (diff < 60_000) return 'just now';
  if (diff < 3_600_000) return Math.floor(diff / 60_000) + 'm ago';
  if (diff < 86_400_000) return Math.floor(diff / 3_600_000) + 'h ago';
  return new Date(unix * 1000).toLocaleDateString(undefined, { month: 'short', day: 'numeric' });
}

/** What a cluster or swarm asks of its peers (`required_attestation_flags`). */
export function attestationRule(flags?: number | null): string {
  const parts = [(flags ?? 0) & 1 && 'peers', (flags ?? 0) & 2 && 'icells'].filter(Boolean);
  return parts.length ? `Attested ${parts.join(' and ')} only` : 'Attestation: your setting';
}

export function clusterCreator(c: { visibility?: string | null; created_by?: { service_name: string } }): string {
  return c.created_by?.service_name || (c.visibility === 'public' ? 'the lobby operator' : 'unknown');
}

export function attestationLabel(flags?: number | null): string {
  const f = flags ?? 0;
  const parts: string[] = [];
  if (f & 1) parts.push('Attested build');
  if (f & 2) parts.push('Attested icell');
  if (f & 4) parts.push('TEE attested');
  return parts.length ? parts.join(', ') : 'Unattested';
}

export const PEER_WARNINGS: Record<string, string> = {
  high_request_rate: 'High request rate',
  token_mismatch: 'Token mismatch',
  high_error_rate: 'High error rate',
  large_payload: 'Large payload',
  slow_response: 'Slow response',
};

export function gpuRuntimeLabel(g?: { cuda_version?: string; producer?: string; source?: string; driver_version?: string } | null): string {
  if (!g) return '—';
  if (g.cuda_version) return g.cuda_version;
  const src = g.source || '';
  if (g.producer === 'Apple' || src.includes('apple')) return 'Metal';
  if (g.producer === 'AMD' || src.includes('amd') || src.includes('rocm')) return g.driver_version ? `ROCm (${g.driver_version})` : 'ROCm';
  return '—';
}

export function isInsideWindow(start: string, end: string, now = new Date()): boolean {
  const parse = (t: string) => {
    const [h, m] = String(t || '00:00').split(':').map((x) => parseInt(x, 10) || 0);
    return h * 60 + m;
  };
  const n = now.getHours() * 60 + now.getMinutes();
  const s = parse(start);
  const e = parse(end);
  if (s === e) return true;
  return s < e ? n >= s && n < e : n >= s || n < e;
}

/** Tone used by status pills; every tone is shown with a label (and usually an icon), never color alone. */
export type Tone = 'good' | 'warn' | 'bad' | 'info' | 'neutral' | 'accent';

export function jobStatusTone(status?: string): Tone {
  switch (status) {
    case 'already_running': case 'ready': case 'settled': case 'done': return 'good';
    case 'downloading': case 'warming': case 'approved': case 'local': case 'running': return 'info';
    case 'pending_approval': case 'pending': return 'warn';
    case 'swarm': return 'accent';
    case 'rejected': case 'failed': case 'no_capacity': case 'mismatched': case 'error': return 'bad';
    default: return 'neutral';
  }
}

export function humanize(s?: string | null): string {
  if (!s) return '';
  const t = s.replace(/_/g, ' ');
  return t.charAt(0).toUpperCase() + t.slice(1);
}
