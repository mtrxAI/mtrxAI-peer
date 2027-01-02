import { enc, get, put } from './api';

/** Option of llama-server (long flag without dashes) to its value. */
export type Settings = Record<string, string>;

export interface SettingOption {
  key: string;
  /** Long flag first, then the short ones. */
  flags: string[];
  kind: 'int' | 'float' | 'bool' | 'flag' | 'choice' | 'text';
  choices?: string[];
  help: string;
}

export interface ModelSettings {
  model: string;
  status: string;
  exit_code?: number | null;
  /** Context that a loaded model really got. */
  context?: number;
  settings: Settings;
  running?: Settings;
}

/** `GET /api/client/llm/servers/:id/models-config`. Only `models` is there when it is not editable. */
export interface ServerModelSettings {
  editable: boolean;
  models: ModelSettings[];
  file?: string;
  problems?: string[];
  models_max?: number;
  defaults?: Settings;
  all?: Settings;
  options?: SettingOption[];
}

export type SettingsChange = { file: string } | { model: string; settings: Settings } | { model: string; flags: string } | { models_max: number };

export const ALL_MODELS = '*';
const url = (server: string) => `/api/client/llm/servers/${enc(server)}/models-config`;
export const loadSettings = (server: string) => get<ServerModelSettings>(url(server));
export const saveSettings = (server: string, change: SettingsChange) => put<ServerModelSettings>(url(server), change);

const isSwitch = (o?: SettingOption) => o?.kind === 'bool' || o?.kind === 'flag';
const quote = (v: string) => (/[\s'"\\]/.test(v) ? (v.includes("'") ? `"${v}"` : `'${v}'`) : v);

/** Settings as a llama-server command line. */
export function toFlags(s: Settings, options: SettingOption[] = []): string {
  return Object.entries(s).map(([k, v]) => {
    const o = options.find((x) => x.key === k);
    if (!isSwitch(o)) return `--${k} ${quote(v)}`;
    if (v === 'true') return `--${k}`;
    return o!.kind === 'bool' ? `--no-${k}` : `--${k}=false`;
  }).join(' ');
}

/** The reverse, to fill the form. The icell checks the values; throws on what it cannot read. */
export function fromFlags(text: string, options: SettingOption[]): Settings {
  const words = (text.match(/(?:"[^"]*"|'[^']*'|[^\s"'])+/g) ?? []).filter((w) => w !== '\\')
    .map((w) => w.replace(/"([^"]*)"|'([^']*)'/g, (_m, a, b) => a ?? b ?? ''));
  const out: Settings = {};
  for (let i = 0; i < words.length; i++) {
    const eq = words[i].startsWith('-') ? words[i].indexOf('=') : -1;
    const flag = eq > 0 ? words[i].slice(0, eq) : words[i];
    const name = flag.replace(/^-+/, '');
    const find = (n: string) => options.find((o) => o.flags.some((f) => f.replace(/^-+/, '') === n));
    let o = flag.startsWith('-') ? find(name) : undefined;
    let on = 'true';
    const positive = { nocb: 'cb', nkvo: 'kvo' }[name] ?? (name.startsWith('no-') ? name.slice(3) : '');
    if (!o && positive) { o = find(positive); on = 'false'; if (o?.kind !== 'bool') o = undefined; }
    if (!o) throw new Error(`“${flag}” is not a setting of this icell`);
    let value = eq > 0 ? words[i].slice(eq + 1) : isSwitch(o) ? on : words[++i];
    if (value === undefined) throw new Error(`${flag} needs a value`);
    if (o.key === 'override-tensor' && out[o.key]) value = out[o.key] + ',' + value;
    out[o.key] = value;
  }
  return out;
}

const KINDS = ['inference-cell', 'inference_cell', 'cell', 'icell', 'llamacpp', 'llama.cpp'];
/** Servers that tell the settings of their models. */
export const showsSettings = (kind?: string | null) => KINDS.includes((kind || '').toLowerCase());
