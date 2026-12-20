import { Injectable, inject } from '@angular/core';
import { MatSnackBar } from '@angular/material/snack-bar';
import { MatDialog } from '@angular/material/dialog';
import { firstValueFrom } from 'rxjs';
import { ConfirmDialog, ConfirmData } from '../shared/confirm-dialog';
import { errMsg } from './api';

@Injectable({ providedIn: 'root' })
export class Notify {
  private snack = inject(MatSnackBar);
  private dialog = inject(MatDialog);

  ok(message: string) {
    this.snack.open(message, undefined, { duration: 3000 });
  }

  error(e: unknown, prefix?: string) {
    const msg = (prefix ? prefix + ': ' : '') + errMsg(e);
    this.snack.open(msg, 'Dismiss', { duration: 8000, panelClass: 'snack-error' });
  }

  async confirm(data: ConfirmData): Promise<boolean> {
    const ref = this.dialog.open(ConfirmDialog, { data, width: '440px', autoFocus: 'dialog' });
    return !!(await firstValueFrom(ref.afterClosed()));
  }

  async copy(text?: string | null, what = 'Copied') {
    if (!text) return;
    try {
      await navigator.clipboard.writeText(text);
      this.ok(what);
    } catch {
      this.snack.open('Copy failed: select the text and copy it manually', undefined, { duration: 4000 });
    }
  }

  /** Runs an async action, reporting failures in a snackbar. Returns true when it succeeded. */
  async run(action: () => Promise<unknown>, okMessage?: string, errPrefix?: string): Promise<boolean> {
    try {
      await action();
      if (okMessage) this.ok(okMessage);
      return true;
    } catch (e) {
      this.error(e, errPrefix);
      return false;
    }
  }
}
