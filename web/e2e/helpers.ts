import { expect } from "@playwright/test";
import type { Page } from "@playwright/test";

export const BASE_URL = process.env.E2E_BASE_URL ?? "http://127.0.0.1:8080";
export const BASE_ORIGIN = new URL(BASE_URL).origin;

export const USER_CREDS = {
  username: process.env.E2E_USER_USERNAME ?? "e2e_user",
  password: process.env.E2E_USER_PASSWORD ?? "E2eUserPass!2026",
};

export const ADMIN_CREDS = {
  username: process.env.E2E_ADMIN_USERNAME ?? "e2e_admin",
  password: process.env.E2E_ADMIN_PASSWORD ?? "E2eAdminPass!2026",
};

export interface SecurityGuard {
  crossOriginRequests: string[];
  cspViolations: string[];
  assertClean: () => void;
}

/**
 * Installs a strict same-origin network wall + persistent CSP violation bridge on a page.
 * Violations are recorded via `exposeFunction` so full-page `goto()` navigations never wipe them.
 */
export async function attachSecurityGuard(page: Page): Promise<SecurityGuard> {
  const crossOriginRequests: string[] = [];
  const cspViolations: string[] = [];

  await page.exposeFunction("__recordCspViolation", (report: string) => {
    if (!cspViolations.includes(report)) {
      cspViolations.push(report);
    }
  });

  await page.addInitScript(() => {
    window.addEventListener("securitypolicyviolation", (event) => {
      const report = [event.effectiveDirective, event.blockedURI].join(" -> ");
      const recorder = (
        window as unknown as { __recordCspViolation?: (value: string) => Promise<void> }
      ).__recordCspViolation;
      if (typeof recorder === "function") {
        void recorder(report);
      }
    });
  });

  await page.route("**/*", async (route) => {
    const url = route.request().url();
    if (url.startsWith("data:") || url.startsWith("blob:") || url.startsWith("about:")) {
      await route.continue();
      return;
    }
    const parsed = new URL(url);
    if (parsed.origin !== BASE_ORIGIN) {
      crossOriginRequests.push(url);
      await route.abort("blockedbyclient");
      return;
    }
    await route.continue();
  });

  page.on("request", (request) => {
    const url = request.url();
    if (url.startsWith("http://") || url.startsWith("https://")) {
      const parsed = new URL(url);
      if (parsed.origin !== BASE_ORIGIN && !crossOriginRequests.includes(url)) {
        crossOriginRequests.push(url);
      }
    }
  });

  return {
    crossOriginRequests,
    cspViolations,
    assertClean: () => {
      expect(crossOriginRequests, "Unexpected cross-origin requests").toEqual([]);
      expect(cspViolations, "Unexpected CSP violations").toEqual([]);
    },
  };
}

export async function loginViaUi(
  page: Page,
  creds: { username: string; password: string },
  path = "/app/login",
  expectedUrl: RegExp = /\/app\/triage/,
): Promise<void> {
  await page.goto(path);
  await expect(page.getByRole("heading", { name: "Login Kantor" })).toBeVisible();
  await page.getByLabel("Username").fill(creds.username);
  await page.getByLabel("Password").fill(creds.password);
  await page.getByRole("button", { name: "Masuk" }).click();
  await expect(page).toHaveURL(expectedUrl);
}

/** Deterministically closes all visible open sessions in the sidebar without fixed sleeps. */
export async function closeOpenSessions(page: Page): Promise<void> {
  const closeButtons = page.getByRole("button", { name: /^Tutup sesi / });
  const initialCount = await closeButtons.count();
  for (let remaining = initialCount; remaining > 0; remaining -= 1) {
    await closeButtons.first().click();
    await expect(closeButtons).toHaveCount(remaining - 1);
  }
}
