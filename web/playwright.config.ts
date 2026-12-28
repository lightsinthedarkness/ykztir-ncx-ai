import { defineConfig } from "@playwright/test";

const baseURL = process.env.E2E_BASE_URL?.trim() || undefined;

export default defineConfig({
  testDir: "./e2e",
  fullyParallel: false,
  workers: 1,
  retries: 0,
  timeout: 45_000,
  expect: {
    timeout: 10_000,
  },
  reporter: [["list"]],
  use: {
    ...(baseURL !== undefined ? { baseURL } : {}),
    browserName: "chromium",
    headless: true,
    trace: "retain-on-failure",
    viewport: { width: 1280, height: 800 },
  },
});
