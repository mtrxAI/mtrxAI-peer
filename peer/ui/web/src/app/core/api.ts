// Minimal JSON helpers over fetch. Every endpoint is same-origin (/api/client/*).

export class ApiError extends Error {
  constructor(message: string, readonly status: number) { super(message); }
}

/** Turns an error body (JSON `{error}` / `{message}` or plain text) into a readable message. */
export function errorText(text: string | null | undefined, fallback = 'Request failed'): string {
  if (!text || !text.trim()) return fallback;
  try {
    const data = JSON.parse(text);
    if (typeof data === 'string') return data;
    return data?.error || data?.message || text;
  } catch {
    return text;
  }
}

export async function api<T = any>(method: string, path: string, body?: unknown, signal?: AbortSignal): Promise<T> {
  const init: RequestInit = { method, headers: {}, signal };
  if (body !== undefined) {
    (init.headers as Record<string, string>)['Content-Type'] = 'application/json';
    init.body = JSON.stringify(body);
  }
  const res = await fetch(path, init);
  const text = await res.text();
  if (!res.ok) throw new ApiError(errorText(text, `${res.status} ${res.statusText}`), res.status);
  if (!text) return {} as T;
  try {
    return JSON.parse(text) as T;
  } catch {
    return text as unknown as T;
  }
}

export const get = <T = any>(path: string, signal?: AbortSignal) => api<T>('GET', path, undefined, signal);
export const post = <T = any>(path: string, body?: unknown) => api<T>('POST', path, body);
export const put = <T = any>(path: string, body?: unknown) => api<T>('PUT', path, body);
export const patch = <T = any>(path: string, body?: unknown) => api<T>('PATCH', path, body);
export const del = <T = any>(path: string) => api<T>('DELETE', path);

export const enc = encodeURIComponent;

export function errMsg(e: unknown): string {
  if (e instanceof Error) return e.message;
  return String(e);
}
