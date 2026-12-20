export interface NavItem { path: string; label: string; icon: string; hint: string; desktopOnly?: boolean; badge?: 'offers'; }
export interface NavGroup { label?: string; items: NavItem[]; }

/** Information architecture: what you use the peer for (Inference), how it connects (Network),
 *  what it has (Resources), and how it performs (Analytics). */
export const NAV: NavGroup[] = [
  { items: [{ path: 'overview', label: 'Overview', icon: 'space_dashboard', hint: 'Health, requests waiting for you, key numbers' }] },
  {
    label: 'Inference',
    items: [
      { path: 'chat', label: 'Chat', icon: 'chat', hint: 'Talk to any local or network model' },
      { path: 'agents', label: 'Agents', icon: 'smart_toy', hint: 'Coding agents in sandboxes, schedules, paired devices' },
      { path: 'camera', label: 'Camera', icon: 'photo_camera', hint: 'Live object detection, OCR and visual questions' },
    ],
  },
  {
    label: 'Network',
    items: [
      { path: 'servers', label: 'Servers', icon: 'dns', hint: 'LLM servers attached to this peer', desktopOnly: true },
      { path: 'clusters', label: 'Clusters', icon: 'hub', hint: 'Lobby-coordinated groups with credits' },
      { path: 'swarms', label: 'Swarms', icon: 'bubble_chart', hint: 'Token-based P2P meshes, no credits' },
      { path: 'peers', label: 'Peers', icon: 'group', hint: 'Live connections, blocking and reports' },
    ],
  },
  {
    label: 'Resources',
    items: [
      { path: 'models', label: 'Models', icon: 'deployed_code', hint: 'Every model you can reach, and what you share', desktopOnly: true },
      { path: 'hardware', label: 'Hardware', icon: 'memory', hint: 'GPU, VRAM and thermal state', desktopOnly: true },
    ],
  },
  { items: [{ path: 'analytics', label: 'Analytics', icon: 'monitoring', hint: 'Usage, credits, traffic and transactions' }] },
];
