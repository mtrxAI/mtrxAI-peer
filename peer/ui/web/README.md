# Peer dashboard (Angular)

Source of the dashboard the peer serves at `/`. It is an Angular 22 + Angular Material (M3, dark) app;
the build output is committed in `../v3` and embedded in the peer binary (`src/api/web_ui.rs`), so
building the peer needs no Node.js. The previous single-file dashboard (`../v2`) is served at
`/classic` while the new one is validated.

## Layout

- `src/app/core`: API client, types, formatters, `StatusStore` (polls `/api/client/status`).
- `src/app/layout`: shell, grouped navigation (Inference / Network / Resources / Analytics), global search.
- `src/app/pages`: one folder per section (overview, chat, agents, camera, servers, clusters, swarms,
  peers, models, hardware, analytics, settings).
- `src/app/shared`, `src/app/dialogs`: reusable components and dialogs.
- Icons are Material Symbols SVGs bundled by `scripts/gen-icons.mjs` (no CDN, no icon font). Use
  `<mat-icon svgIcon="name">`; the script picks up names used in templates and `icon: 'name'` fields.

## Commands

```bash
npm ci
npm start          # dev server on :4200, proxies /api, /v1 and /assets to a local peer (proxy.conf.json)
npm run build      # regenerates icons and writes ../v3 — commit it together with the source change
```

CI (`web-ui` job in `.github/workflows/test.yml`) rebuilds and fails when `../v3` is out of date. The release
workflows (`release.yml` Docker, desktop and Android jobs, `release-container.yml`) run `npm ci && npm run build`
before compiling the peer, so every release embeds a fresh build of this source (with a warning if the
committed `../v3` differs).

## Conventions

- `index.html` has no `<base>`: hash links must stay on the page's own address. With a base, `#/chat` moves the
  browser to another path (a reload then fails) or drops `?surface=mobile`. `deployUrl` points the bundles to `/ui/`.
- Talk only to the peer's existing `/api/client/*` endpoints. Backend changes the UI would like are
  tracked in a GitHub issue rather than made here.
- Charts: one y-axis per chart, fixed series colors (`--series-*` / `SERIES`), legend only with two or
  more series. Status colors are reserved for state and always come with a label.
- `?surface=mobile` (Android/iOS shell) switches to the phone layout: bottom navigation, desktop-only
  sections hidden.
