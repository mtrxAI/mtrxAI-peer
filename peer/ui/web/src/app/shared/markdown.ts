import { Pipe, PipeTransform, inject } from '@angular/core';
import { DomSanitizer, SafeHtml } from '@angular/platform-browser';
import { marked } from 'marked';
import DOMPurify from 'dompurify';

// Links in model output open in a new tab, so a click never navigates the dashboard away,
// and the opened page gets no handle back to it.
DOMPurify.addHook('afterSanitizeAttributes', (node) => {
  if (node.tagName === 'A' && node.getAttribute('href')) {
    node.setAttribute('target', '_blank');
    node.setAttribute('rel', 'noopener noreferrer');
  }
});

function escapeHtml(raw: string): string {
  const d = document.createElement('div');
  d.textContent = raw;
  return d.innerHTML;
}

/**
 * Renders model output (chat, agents, camera, ...) as sanitized Markdown (marked + DOMPurify).
 * Every place that shows LLM text should go through this or the `md` pipe.
 */
export function renderMarkdown(text: string | null | undefined): string {
  const raw = text == null ? '' : String(text);
  if (!raw) return '';
  try {
    const html = marked.parse(raw, { breaks: true, gfm: true, async: false }) as string;
    return DOMPurify.sanitize(html, { ADD_ATTR: ['target'] });
  } catch {
    return escapeHtml(raw);
  }
}

/** Plain text of a Markdown answer, without its syntax: for read-aloud and similar. */
export function markdownToText(text: string | null | undefined): string {
  // A <template> is inert: images in the answer are not fetched while we read its text.
  const t = document.createElement('template');
  t.innerHTML = renderMarkdown(text);
  const d = t.content;
  d.querySelectorAll('li, p, br, h1, h2, h3, h4, h5, h6, tr, pre').forEach((el) => el.append('\n'));
  return (d.textContent || '').replace(/\n{3,}/g, '\n\n').trim();
}

@Pipe({ name: 'md' })
export class MarkdownPipe implements PipeTransform {
  private san = inject(DomSanitizer);
  transform(text: string | null | undefined): SafeHtml {
    // Already sanitized by DOMPurify; bypass Angular's sanitizer so code blocks/tables keep their markup.
    return this.san.bypassSecurityTrustHtml(renderMarkdown(text));
  }
}
