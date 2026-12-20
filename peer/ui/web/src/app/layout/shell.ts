import { Component, computed, inject, signal } from '@angular/core';
import { Router, RouterLink, RouterLinkActive, RouterOutlet, NavigationEnd } from '@angular/router';
import { toSignal } from '@angular/core/rxjs-interop';
import { filter, map } from 'rxjs';
import { BreakpointObserver } from '@angular/cdk/layout';
import { MatSidenavModule } from '@angular/material/sidenav';
import { MatToolbarModule } from '@angular/material/toolbar';
import { MatIconModule } from '@angular/material/icon';
import { MatButtonModule } from '@angular/material/button';
import { MatListModule } from '@angular/material/list';
import { MatMenuModule } from '@angular/material/menu';
import { MatBadgeModule } from '@angular/material/badge';
import { MatTooltipModule } from '@angular/material/tooltip';
import { MatDividerModule } from '@angular/material/divider';
import { StatusStore } from '../core/status.store';
import { Notify } from '../core/notify';
import { NAV, NavItem } from './nav';
import { GlobalSearch } from './global-search';
import { OffersMenu } from './offers-menu';

@Component({
  selector: 'app-shell',
  imports: [RouterOutlet, RouterLink, RouterLinkActive, MatSidenavModule, MatToolbarModule, MatIconModule, MatButtonModule,
    MatListModule, MatMenuModule, MatBadgeModule, MatTooltipModule, MatDividerModule, GlobalSearch, OffersMenu],
  templateUrl: './shell.html',
  styleUrl: './shell.scss',
})
export class Shell {
  readonly store = inject(StatusStore);
  private notify = inject(Notify);
  private router = inject(Router);
  private bp = inject(BreakpointObserver);

  readonly mobile = this.store.mobile;
  readonly narrow = toSignal(this.bp.observe('(max-width: 960px)').pipe(map((r) => r.matches)), { initialValue: false });
  readonly overlay = computed(() => this.mobile || this.narrow());
  readonly collapsed = signal(localStorage.getItem('mtrxai_nav_collapsed') === '1');
  readonly drawerOpen = signal(false);
  readonly url = toSignal(this.router.events.pipe(filter((e) => e instanceof NavigationEnd), map(() => this.router.url)), { initialValue: this.router.url });

  readonly groups = NAV.map((g) => ({ ...g, items: g.items.filter((i) => !(this.mobile && i.desktopOnly)) })).filter((g) => g.items.length);
  readonly bottomNav: NavItem[] = [
    { path: 'chat', label: 'Chat', icon: 'chat', hint: '' },
    { path: 'agents', label: 'Agents', icon: 'smart_toy', hint: '' },
    { path: 'camera', label: 'Camera', icon: 'photo_camera', hint: '' },
    { path: 'clusters', label: 'Network', icon: 'hub', hint: '' },
  ];
  readonly fullBleed = computed(() => /^\/(chat|agents)/.test(this.url()));

  readonly lobbyTone = computed(() => (this.store.status()?.lobby_connected ? 'good' : 'bad'));

  toggleCollapsed() {
    this.collapsed.update((v) => !v);
    localStorage.setItem('mtrxai_nav_collapsed', this.collapsed() ? '1' : '0');
  }

  navClicked() {
    if (this.overlay()) this.drawerOpen.set(false);
  }

  isNetworkActive() {
    return /^\/(clusters|swarms|peers|servers)/.test(this.url());
  }

  async network(action: 'disconnect-all' | 'connect-all' | 'pause' | 'resume') {
    if (action === 'disconnect-all') {
      const ok = await this.notify.confirm({ title: 'Disconnect from all networks?', message: 'Every cluster and swarm connection is dropped until you reconnect.', confirm: 'Disconnect', danger: true });
      if (!ok) return;
    }
    await this.notify.run(() => {
      if (action === 'pause' || action === 'resume') return this.store.pauseAll(action === 'pause');
      return this.store.networkAction(action);
    }, {
      'disconnect-all': 'Disconnected from all networks', 'connect-all': 'Reconnecting to all networks',
      pause: 'Remote jobs paused', resume: 'Remote jobs resumed',
    }[action]);
  }
}
