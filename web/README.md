# opendesign-web-portal (Module #4)

Standalone intranet UI for the Rust `triage-engine`. Same origin, no CDN, no persisted
tokens. See [spec/SPEC-opendesign-web-portal.md](../spec/SPEC-opendesign-web-portal.md) and
[tasks/plan-opendesign-web-portal.md](../tasks/plan-opendesign-web-portal.md).

## Status

Task 1 (scaffold) only: Vite + React 19 + TypeScript strict, ESLint (flat), Vitest,
OpenDesign tokens, and the offline bundle check. Routing, auth and every feature page arrive
in later tasks; this tree intentionally has no API client yet.

## Commands

| Command | Purpose |
| :--- | :--- |
| `pnpm run dev` | Vite dev server at `http://127.0.0.1:5173/app/` with `/api`, `/healthz`, `/readyz` proxied to `127.0.0.1:8080` |
| `pnpm run typecheck` | `tsc --noEmit` |
| `pnpm run lint` | `eslint . --max-warnings 0` |
| `pnpm run test` | `vitest run` (fast; no coverage thresholds) |
| `pnpm run test:cov` | coverage gate (>= 80% for `src/lib`, `src/components`, `src/features`) |
| `pnpm run build` | `vite build` into `web/dist` |
| `pnpm run check:offline` | static scan for third-party URLs in `dist` |

## Notes

- `base: "/app/"` and `basename="/app"` are load-bearing: the Rust API serves `web/dist` at
  `/app` (spec §2.3). Changing one without the other breaks deep links.
- Fonts are bundled from `@fontsource-variable/*` (OFL) into `/app/assets/*`, so they inherit
  the immutable cache rule and never touch a CDN.
- The pnpm store used on this workstation lives at `web/.pnpm-store` because the default store
  directory is outside the sandboxed workspace; it is git-ignored.
- `scripts/check-offline-bundle.mjs` tolerates only inert identifiers: the `www.w3.org`
  namespace paths, React 19's `react.dev/errors/` messages, react-router's documentation and
  IE11-polyfill warning links, and the `http://localhost` origin react-router uses to parse
  relative URLs. None is ever fetched; the runtime Playwright check is the authoritative gate.
  Any other host fails the build gate.
