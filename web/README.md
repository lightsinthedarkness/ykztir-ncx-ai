# opendesign-web-portal (Module #4)

Standalone intranet UI for the Rust `triage-engine`. Same origin, no CDN, no persisted
tokens. See [spec/SPEC-opendesign-web-portal.md](../spec/SPEC-opendesign-web-portal.md) and
[tasks/plan-opendesign-web-portal.md](../tasks/plan-opendesign-web-portal.md).

## Status

Features complete through Task 7 (login, triage workspace, SOP citations and screenshots,
handover, admin documents/assets/gaps/audit). Task 8 is the final integration gate: the real
`web/dist` bundle is served by the hardened `/app` handler and exercised end-to-end by
`crates/triage-engine/tests/portal_dist_e2e_test.rs`.

## Commands

| Command | Purpose |
| :--- | :--- |
| `pnpm run dev` | Vite dev server at `http://127.0.0.1:5173/app/` with `/api`, `/healthz`, `/readyz` proxied to `127.0.0.1:8080` |
| `pnpm run typecheck` | `tsc --noEmit` |
| `pnpm run lint` | `eslint . --max-warnings 0` |
| `pnpm run test` | `vitest run` (fast; no coverage thresholds) |
| `pnpm run test:cov` | coverage gate (>= 80% per file for `src/lib`, `src/components`, `src/features`) |
| `pnpm run build` | `vite build` into `web/dist` |
| `pnpm run check:offline` | static scan for third-party URLs in `dist` |

## Security model (spec D1)

- Access and refresh tokens live in memory only. Nothing is written to
  `localStorage`/`sessionStorage`/`indexedDB`/cookies; a reload needs a fresh login.
- Every request is same-origin (`authFetch` rejects absolute URLs, backslashes and control
  characters); the bearer header never rides on `img` tags, so images go through
  `AuthenticatedImage` and blob URLs.
- Zero CDN. Fonts are bundled locally, and the production CSP is
  `style-src 'self'` with `base-uri 'none'` and `frame-ancestors 'none'`; no inline styles
  or `dangerouslySetInnerHTML` exist in the tree.
- Markdown answers render through `SafeMarkdown` (react-markdown + remark-gfm, **no**
  `rehype-raw`): raw HTML is escaped to text, images are dropped, and links must be
  `http(s)` (normalised, no userinfo), `/app…` (no traversal) or `#fragment`.
- Refreshes are single-flight and epoch-guarded; a reused refresh token terminates the
  session with a visible security notice.

## Inert allowlist (`scripts/check-offline-bundle.mjs`)

The gate tolerates only identifiers that are never fetched:

- the five `www.w3.org` namespace paths (including MathML);
- `https://react.dev/errors/` (React 19 error-decoder text);
- exactly four `github.com` documentation paths:
  `/ungap/url-search-params` (and its sentence-final `.` form),
  `/syntax-tree/hast-util-to-jsx-runtime`, `/remarkjs/react-markdown/blob/main/changelog.md`;
- `https://reactrouter.com/en/main/…` (console-warning links);
- the `http://localhost` base origin react-router and `SafeMarkdown` use to parse relative
  URLs.

Any other host fails the gate. No wildcard is allowed; new entries need review.

## Production serving

Build first, then point the API at the bundle (absolute path):

```bash
cd web && pnpm run build && pnpm run check:offline
TRIAGE_PORTAL_STATIC_DIR="$(pwd)/dist" cargo run -p triage-engine
```

The API serves the bundle at `/app` (deep links fall back to `index.html`), hashed assets
under `/app/assets/` with `immutable` caching, and `no-store` for HTML. A missing asset is
a plain 404, never HTML. To exercise this path in CI:

```bash
TRIAGE_PORTAL_DIST_DIR="$(pwd)/web/dist" \
  cargo test -p triage-engine --test portal_dist_e2e_test
```

## Notes

- `base: "/app/"` and `basename="/app"` are load-bearing: the Rust API serves `web/dist` at
  `/app` (spec §2.3). Changing one without the other breaks deep links.
- The pnpm store used on this workstation lives at `web/.pnpm-store` because the default store
  directory is outside the sandboxed workspace; it is git-ignored.
