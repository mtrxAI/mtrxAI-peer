import { Routes } from '@angular/router';
import { MOBILE_SURFACE } from './core/surface';

export const routes: Routes = [
  { path: '', pathMatch: 'full', redirectTo: MOBILE_SURFACE ? 'chat' : (localStorage.getItem('mtrxai_last_route') || 'overview') },
  { path: 'overview', title: 'Overview · mtrxAI', loadComponent: () => import('./pages/overview/overview').then((m) => m.OverviewPage) },
  { path: 'chat', title: 'Chat · mtrxAI', loadComponent: () => import('./pages/chat/chat').then((m) => m.ChatPage) },
  { path: 'agents', title: 'Agents · mtrxAI', loadComponent: () => import('./pages/agents/agents').then((m) => m.AgentsPage) },
  { path: 'camera', title: 'Camera · mtrxAI', loadComponent: () => import('./pages/camera/camera').then((m) => m.CameraPage) },
  { path: 'servers', title: 'Servers · mtrxAI', loadComponent: () => import('./pages/servers/servers').then((m) => m.ServersPage) },
  { path: 'clusters', title: 'Clusters · mtrxAI', loadComponent: () => import('./pages/clusters/clusters').then((m) => m.ClustersPage) },
  { path: 'swarms', title: 'Swarms · mtrxAI', loadComponent: () => import('./pages/swarms/swarms').then((m) => m.SwarmsPage) },
  { path: 'peers', title: 'Peers · mtrxAI', loadComponent: () => import('./pages/peers/peers').then((m) => m.PeersPage) },
  { path: 'models', title: 'Models · mtrxAI', loadComponent: () => import('./pages/models/models').then((m) => m.ModelsPage) },
  { path: 'hardware', title: 'Hardware · mtrxAI', loadComponent: () => import('./pages/hardware/hardware').then((m) => m.HardwarePage) },
  { path: 'analytics', title: 'Analytics · mtrxAI', loadComponent: () => import('./pages/analytics/analytics').then((m) => m.AnalyticsPage) },
  { path: 'settings', title: 'Settings · mtrxAI', loadComponent: () => import('./pages/settings/settings').then((m) => m.SettingsPage) },
  // Old tab names (bookmarks / localStorage from the previous dashboard).
  { path: 'activity', redirectTo: 'analytics' },
  { path: 'llm', redirectTo: 'servers' },
  { path: '**', redirectTo: 'overview' },
];
