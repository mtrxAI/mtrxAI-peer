// Reads files the user attaches: their text (plain, PDF, Word, Excel, PowerPoint) or a picture.

/** A file attached to a chat message. */
export interface ChatAttachment { name: string; size: number; text?: string; image?: string; }

/** Longest text kept from one file (about 75,000 tokens). */
export const MAX_TEXT_CHARS = 300_000;
const MAX_FILE_BYTES = 50 * 1024 * 1024;
const IMAGE_SIDE = 1280;
const OFFICE = ['docx', 'xlsx', 'pptx'];

const ext = (name: string) => (name.includes('.') ? name.split('.').pop()!.toLowerCase() : '');

export function isImage(f: File): boolean {
  if (f.type === 'image/svg+xml') return false;
  return f.type.startsWith('image/') || ['png', 'jpg', 'jpeg', 'webp', 'gif', 'bmp', 'heic', 'avif'].includes(ext(f.name));
}

/** Documents whose text has to be extracted before a model or a command-line tool can use it. */
export function isDocument(name: string): boolean {
  return ext(name) === 'pdf' || OFFICE.includes(ext(name));
}

export async function readForChat(f: File): Promise<ChatAttachment> {
  if (f.size > MAX_FILE_BYTES) throw new Error(`${f.name} is larger than 50 MB`);
  if (isImage(f)) return { name: f.name, size: f.size, image: await shrinkImage(f, f.name) };
  let text = (isDocument(f.name) ? await documentText(f) : await plainText(f)).trim();
  if (!text) throw new Error(`${f.name} is empty`);
  if (text.length > MAX_TEXT_CHARS) text = text.slice(0, MAX_TEXT_CHARS) + `\n[… only the first ${MAX_TEXT_CHARS} characters of the file are included]`;
  return { name: f.name, size: f.size, text };
}

async function plainText(f: File): Promise<string> {
  const bytes = new Uint8Array(await f.arrayBuffer());
  if (bytes[0] === 0xff && bytes[1] === 0xfe) return new TextDecoder('utf-16le').decode(bytes);
  if (bytes[0] === 0xfe && bytes[1] === 0xff) return new TextDecoder('utf-16be').decode(bytes);
  if (bytes.subarray(0, 8192).includes(0)) throw new Error(`${f.name} is not a text, PDF, Office or image file, so the model cannot read it`);
  try {
    return new TextDecoder('utf-8', { fatal: true }).decode(bytes);
  } catch {
    return new TextDecoder('windows-1252').decode(bytes);
  }
}

export async function documentText(f: File): Promise<string> {
  const bytes = new Uint8Array(await f.arrayBuffer());
  let text: string;
  try {
    text = ext(f.name) === 'pdf' ? await pdfText(bytes) : await officeText(bytes, ext(f.name));
  } catch (e) {
    if ((e as Error)?.name === 'PasswordException') throw new Error(`${f.name} is protected by a password`);
    throw new Error(`${f.name} could not be read: ${(e as Error)?.message || e}`);
  }
  if (!text.trim()) throw new Error(`${f.name} contains no text. If it is a scan, attach the pages as images`);
  return text;
}

async function pdfText(data: Uint8Array): Promise<string> {
  // Loaded only when a PDF is attached. The worker runs in the page: no second file to find under
  // the app's address, which differs between the browser and the desktop and phone apps.
  const [pdf, worker] = await Promise.all([
    import('pdfjs-dist/legacy/build/pdf.min.mjs'),
    import('pdfjs-dist/legacy/build/pdf.worker.min.mjs'),
  ]);
  (globalThis as any).pdfjsWorker = worker;
  const task = pdf.getDocument({ data, useSystemFonts: true, verbosity: 0 });
  try {
    const doc = await task.promise;
    const pages: string[] = [];
    let chars = 0;
    for (let i = 1; i <= doc.numPages && chars < MAX_TEXT_CHARS; i++) {
      const page = await doc.getPage(i);
      const content = await page.getTextContent();
      const text = content.items.map((t) => ('str' in t ? t.str + (t.hasEOL ? '\n' : '') : '')).join('').trim();
      page.cleanup();
      if (!text) continue;
      pages.push(`[Page ${i}]\n${text}`);
      chars += text.length;
    }
    return pages.join('\n\n');
  } finally {
    await task.destroy();
  }
}

async function officeText(data: Uint8Array, kind: string): Promise<string> {
  const { unzip, strFromU8 } = await import('fflate');
  const wanted = /^(word\/document|xl\/workbook|xl\/sharedStrings|xl\/_rels\/workbook\.xml|xl\/worksheets\/[^/]+|ppt\/slides\/slide\d+)\.(xml|rels)$/;
  const files = await new Promise<Record<string, Uint8Array>>((res, rej) =>
    unzip(data, { filter: (f) => wanted.test(f.name) && f.originalSize < 200 * 1024 * 1024 }, (e, r) => (e ? rej(e) : res(r))));
  const parse = (path: string) => (files[path] ? new DOMParser().parseFromString(strFromU8(files[path]), 'application/xml') : null);
  const all = (n: Document | Element, tag: string) => Array.from(n.getElementsByTagNameNS('*', tag));
  /** Text of a paragraph, with its tabs and line breaks. */
  const run = (p: Element) => Array.from(p.getElementsByTagNameNS('*', '*'))
    .map((n) => (n.localName === 't' ? n.textContent : n.localName === 'tab' && n.parentElement?.localName === 'r' ? '\t' : n.localName === 'br' ? '\n' : '')).join('');

  if (kind === 'docx') {
    const body = parse('word/document.xml');
    if (!body) throw new Error('not a Word document');
    const out: string[] = [];
    const walk = (n: Element) => {
      for (const c of Array.from(n.children)) {
        if (c.localName === 'p') out.push(run(c));
        else if (c.localName === 'tbl') {
          for (const row of all(c, 'tr')) out.push(Array.from(row.children).filter((x) => x.localName === 'tc').map((x) => all(x, 'p').map(run).join(' ')).join('\t'));
        } else walk(c);
      }
    };
    walk(body.documentElement);
    return out.join('\n');
  }
  if (kind === 'pptx') {
    const slides = Object.keys(files).filter((n) => n.startsWith('ppt/slides/')).sort((a, b) => +a.match(/\d+/)![0] - +b.match(/\d+/)![0]);
    if (!slides.length) throw new Error('not a PowerPoint presentation');
    return slides.map((s) => ({ n: s.match(/\d+/)![0], text: all(parse(s)!, 'p').map(run).filter((t) => t.trim()).join('\n') }))
      .filter((s) => s.text).map((s) => `[Slide ${s.n}]\n${s.text}`).join('\n\n');
  }
  const book = parse('xl/workbook.xml');
  if (!book) throw new Error('not an Excel workbook');
  const shared = all(parse('xl/sharedStrings.xml') ?? document.implementation.createDocument(null, 'x'), 'si')
    .map((si) => all(si, 't').filter((t) => t.parentElement?.localName !== 'rPh').map((t) => t.textContent).join(''));
  const rels = new Map(all(parse('xl/_rels/workbook.xml.rels') ?? document.implementation.createDocument(null, 'x'), 'Relationship').map((r) => [r.getAttribute('Id'), r.getAttribute('Target') || '']));
  const column = (ref: string) => [...ref.replace(/\d/g, '')].reduce((n, c) => n * 26 + c.charCodeAt(0) - 64, 0) - 1;
  const out: string[] = [];
  for (const s of all(book, 'sheet')) {
    const id = Array.from(s.attributes).find((a) => a.localName === 'id')?.value ?? '';
    const target = rels.get(id) || '';
    const sheet = parse(target.startsWith('/') ? target.slice(1) : 'xl/' + target);
    if (!sheet) continue;
    const rows = all(sheet, 'row').map((r) => {
      const cells: string[] = [];
      for (const c of all(r, 'c')) {
        const v = all(c, 'v')[0]?.textContent ?? '';
        const type = c.getAttribute('t');
        const value = type === 's' ? shared[+v] ?? '' : type === 'inlineStr' ? all(c, 't').map((t) => t.textContent).join('') : type === 'b' ? (v === '1' ? 'TRUE' : 'FALSE') : v;
        const at = column(c.getAttribute('r') || '');
        cells[at >= 0 && at < 16384 ? at : cells.length] = value;
      }
      return Array.from(cells, (x) => x ?? '').join('\t');
    });
    if (rows.some((r) => r.trim())) out.push(`[Sheet ${s.getAttribute('name')}]\n${rows.join('\n')}`);
  }
  return out.join('\n\n');
}

/** Redraws a picture upright as a JPEG of at most `side` pixels (and `maxChars` as `data:` URL). */
export async function shrinkImage(src: Blob, name: string, maxChars = Infinity): Promise<string> {
  const bmp = await createImageBitmap(src).catch(() => { throw new Error(`${name} is an image format this app cannot open. Use PNG, JPEG or WebP`); });
  try {
    for (let side = IMAGE_SIDE; ; side = Math.round(side * 0.75)) {
      const k = Math.min(1, side / Math.max(bmp.width, bmp.height));
      const canvas = document.createElement('canvas');
      canvas.width = Math.max(1, Math.round(bmp.width * k));
      canvas.height = Math.max(1, Math.round(bmp.height * k));
      const g = canvas.getContext('2d')!;
      g.fillStyle = '#fff';
      g.fillRect(0, 0, canvas.width, canvas.height);
      g.drawImage(bmp, 0, 0, canvas.width, canvas.height);
      const url = canvas.toDataURL('image/jpeg', 0.82);
      if (url.length <= maxChars || side < 200) return url;
    }
  } finally {
    bmp.close();
  }
}

export function toBase64(b: Blob): Promise<string> {
  return new Promise((res, rej) => {
    const r = new FileReader();
    r.onload = () => res(String(r.result).split(',')[1] || '');
    r.onerror = () => rej(new Error('the file could not be read'));
    r.readAsDataURL(b);
  });
}
