import { Pipe, PipeTransform, inject } from '@angular/core';
import { DomSanitizer, SafeHtml } from '@angular/platform-browser';
import { marked } from 'marked';
import DOMPurify from 'dompurify';

/** Renders model output as sanitized Markdown (marked + DOMPurify). */
export function renderMarkdown(text: string | null | undefined): string {
  const raw = text == null ? '' : String(text);
  if (!raw) return '';
  try {
    const html = marked.parse(raw, { breaks: true, gfm: true, async: false }) as string;
    return DOMPurify.sanitize(html);
  } catch {
    const d = document.createElement('div');
    d.textContent = raw;
    return d.innerHTML;
  }
}

@Pipe({ name: 'md' })
export class MarkdownPipe implements PipeTransform {
  private san = inject(DomSanitizer);
  transform(text: string | null | undefined): SafeHtml {
    // Already sanitized by DOMPurify; bypass Angular's sanitizer so code blocks/tables keep their markup.
    return this.san.bypassSecurityTrustHtml(renderMarkdown(text));
  }
}
