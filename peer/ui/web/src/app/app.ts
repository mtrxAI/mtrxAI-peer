import { Component, OnInit, inject, signal } from '@angular/core';
import { NavigationEnd, Router } from '@angular/router';
import { MatProgressSpinnerModule } from '@angular/material/progress-spinner';
import { MatButtonModule } from '@angular/material/button';
import { filter } from 'rxjs';
import { StatusStore } from './core/status.store';
import { Shell } from './layout/shell';
import { SetupWizard } from './setup/setup';
import { errMsg } from './core/api';

@Component({
  selector: 'app-root',
  imports: [Shell, SetupWizard, MatProgressSpinnerModule, MatButtonModule],
  template: `
    @if (error()) {
      <div class="center"><div class="stack" style="align-items:center;text-align:center">
        <img src="/assets/logo.svg" width="48" alt="" /><h2>Cannot reach this peer</h2>
        <p class="muted">{{ error() }}</p><button mat-flat-button (click)="load()">Retry</button></div></div>
    } @else if (!store.setup()) {
      <div class="center"><mat-spinner diameter="36" /></div>
    } @else if (!store.setup()!.complete) {
      <app-setup />
    } @else {
      <app-shell />
    }
  `,
  styles: `.center { height: 100dvh; display: grid; place-items: center; }`,
})
export class App implements OnInit {
  readonly store = inject(StatusStore);
  private router = inject(Router);
  readonly error = signal('');

  ngOnInit() {
    void this.load();
    if (!this.store.mobile) {
      this.router.events.pipe(filter((e) => e instanceof NavigationEnd)).subscribe((e) => {
        const path = (e as NavigationEnd).urlAfterRedirects.split('?')[0].replace(/^\//, '');
        if (path) localStorage.setItem('mtrxai_last_route', path);
      });
    }
  }

  async load() {
    this.error.set('');
    try {
      await this.store.init();
    } catch (e) {
      this.error.set(errMsg(e));
    }
  }
}
