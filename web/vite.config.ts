import react from "@vitejs/plugin-react";
import { defineConfig } from "vitest/config";

/**
 * The portal is always mounted under `/app/` (spec D2): dev server, build output and the
 * Rust static mount must agree on that prefix, otherwise `basename="/app"` breaks.
 */
export default defineConfig({
  base: "/app/",
  plugins: [react()],
  server: {
    host: "127.0.0.1",
    port: 5173,
    strictPort: true,
    proxy: {
      // Same-origin only: no CORS is ever added on the Rust side (spec §2.4).
      "/api": { target: "http://127.0.0.1:8080", changeOrigin: false },
      "/healthz": { target: "http://127.0.0.1:8080", changeOrigin: false },
      "/readyz": { target: "http://127.0.0.1:8080", changeOrigin: false },
    },
  },
  build: {
    target: "es2022",
    sourcemap: false,
    // Strict CSP `font-src 'self'` forbids `data:` font URIs; never inline assets into CSS/JS.
    assetsInlineLimit: 0,
    rollupOptions: {
      output: {
        // TriageWorkspacePage stays eager and pulls react-markdown + remark-gfm, so those
        // two go to their own chunk to keep the landing chunk <= 500,000 bytes (spec 7.2).
        manualChunks: {
          markdown: ["react-markdown", "remark-gfm"],
          xyflow: ["@xyflow/react"],
        },
      },
    },
  },
  test: {
    environment: "jsdom",
    setupFiles: ["./src/test/setup.ts"],
    include: ["src/**/*.test.{ts,tsx}"],
    coverage: {
      provider: "v8",
      reportsDirectory: "./coverage",
      include: ["src/lib/**", "src/components/**", "src/features/**"],
      exclude: ["src/lib/api/types.ts", "**/*.d.ts", "src/main.tsx"],
      thresholds: {
        perFile: true,
        lines: 80,
        functions: 80,
        branches: 80,
        statements: 80,
      },
    },
  },
});
