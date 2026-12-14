import AxeBuilder from "@axe-core/playwright";
import { expect, test } from "@playwright/test";
import {
  ADMIN_CREDS,
  attachSecurityGuard,
  loginViaUi,
  USER_CREDS,
} from "./helpers";

async function expectZeroSevereAxe(page: import("@playwright/test").Page, label: string) {
  const results = await new AxeBuilder({ page })
    .withTags(["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"])
    .analyze();
  const severe = results.violations.filter(
    (v) => v.impact === "critical" || v.impact === "serious",
  );
  expect(severe, `Axe violations on ${label}: ${JSON.stringify(severe, null, 2)}`).toEqual([]);
}

test.describe("T3 Extended E2E: Unlimited Sessions, Collapsible Sidebar & Split AI Kanban", () => {
  test("unlimited open sessions (>20), collapsible sidebar, quick search, and 2-step Tutup Semua", async ({
    page,
    request,
    baseURL,
  }) => {
    test.setTimeout(180_000);
    const guard = await attachSecurityGuard(page);
    const origin = baseURL ?? "http://127.0.0.1:8080";

    // 1. Prove backend accepts >20 simultaneous open sessions (TRIAGE_MAX_OPEN_SESSIONS=0).
    const loginRes = await request.post(`${origin}/api/v1/auth/login`, {
      data: { username: USER_CREDS.username, password: USER_CREDS.password },
    });
    expect(loginRes.status()).toBe(200);
    const loginBody = (await loginRes.json()) as { access_token: string };
    const authHeader = { Authorization: `Bearer ${loginBody.access_token}` };

    const createdIds: string[] = [];
    try {
      for (let i = 0; i < 21; i++) {
        let res = await request.post(`${origin}/api/v1/sessions`, {
          headers: authHeader,
          data: { segment: i === 20 ? "EBIS" : "WIBS" },
        });
        if (res.status() === 429) {
          const errBody = (await res.json().catch(() => null)) as {
            error?: { code?: string; details?: { retry_after_secs?: number } };
          } | null;
          if (errBody?.error?.code === "RATE_LIMITED") {
            const waitSecs = Math.min(Math.max(errBody.error.details?.retry_after_secs ?? 2, 1), 65);
            await new Promise((resolve) => setTimeout(resolve, waitSecs * 1000));
            res = await request.post(`${origin}/api/v1/sessions`, {
              headers: authHeader,
              data: { segment: i === 20 ? "EBIS" : "WIBS" },
            });
          }
        }
        expect(res.status(), `Session #${i + 1} must not hit SESSION_LIMIT`).toBe(201);
        const body = (await res.json()) as { session_id: string };
        createdIds.push(body.session_id);
      }

      // 2. Open UI as uat_user and verify new SessionSidebar UX (search >=6, collapse/expand, 2-step close).
      await loginViaUi(page, USER_CREDS);
      const searchBox = page.getByRole("searchbox", { name: "Cari sesi" });
      await expect(searchBox).toBeVisible();
      await searchBox.fill("EBIS");
      await expect(page.getByText("EBIS · INTERVIEW")).toBeVisible();
      await searchBox.fill("");

      await page.getByRole("button", { name: "Lipat riwayat sesi" }).click();
      await expect(searchBox).toHaveCount(0);
      await page.getByRole("button", { name: "Buka riwayat sesi" }).click();
      await expect(searchBox).toBeVisible();

      // Verify 2-step Tutup Semua confirmation cancel path first.
      await page.getByRole("button", { name: "Tutup Semua" }).click();
      await expect(page.getByRole("button", { name: /^Yakin \(/ })).toBeVisible();
      await page.getByRole("button", { name: "Batal" }).click();

      await expectZeroSevereAxe(page, "/app/triage (SessionSidebar with 21 open sessions)");

      // Verify 2-step Tutup Semua confirm (Yakin) path closes all open sessions.
      await page.getByRole("button", { name: "Tutup Semua" }).click();
      const confirmCloseAllBtn = page.getByRole("button", { name: /^Yakin \(/ });
      await expect(confirmCloseAllBtn).toBeVisible();
      await confirmCloseAllBtn.click();
      await expect(page.getByRole("button", { name: "Tutup Semua" })).toHaveCount(0, {
        timeout: 120_000,
      });
      await expect(page.getByLabel("0 sesi aktif")).toBeVisible({ timeout: 120_000 });

      guard.assertClean();
    } finally {
      // Clean up all test sessions created during this run so UAT stays tidy.
      for (const sid of createdIds) {
        await request.post(`${origin}/api/v1/sessions/${sid}/close`, {
          headers: authHeader,
        });
      }
      await request.post(`${origin}/api/v1/auth/logout`, { headers: authHeader });
    }
  });

  test("admin_sop opens Vibe-Kanban Split AI Assistant (Tanya AI) with zero CSP/axe violations", async ({
    page,
  }) => {
    const guard = await attachSecurityGuard(page);
    await loginViaUi(page, ADMIN_CREDS);

    await page.getByRole("link", { name: "Automation" }).click();
    await expect(page).toHaveURL(/\/app\/admin\/board$/);

    const tanyaAi = page.getByRole("button", { name: "Tanya AI" }).first();
    await expect(tanyaAi).toBeVisible();
    await tanyaAi.click();

    await expect(page.getByRole("complementary", { name: /Asisten AI/i })).toBeVisible();
    await expectZeroSevereAxe(page, "/app/admin/board with Split AI Assistant");
    guard.assertClean();
  });
});
