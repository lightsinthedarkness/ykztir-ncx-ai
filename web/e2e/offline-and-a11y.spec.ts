import AxeBuilder from "@axe-core/playwright";
import { expect, test } from "@playwright/test";
import {
  ADMIN_CREDS,
  attachSecurityGuard,
  closeOpenSessions,
  loginViaUi,
  USER_CREDS,
} from "./helpers";

async function expectZeroSeriousAxeViolations(page: import("@playwright/test").Page, label: string) {
  const results = await new AxeBuilder({ page })
    .withTags(["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"])
    .analyze();
  const severe = results.violations.filter(
    (violation) => violation.impact === "critical" || violation.impact === "serious",
  );
  expect(
    severe,
    `Axe critical/serious violations on ${label}: ${JSON.stringify(severe, null, 2)}`,
  ).toEqual([]);
}

async function expectNoHorizontalOverflow(page: import("@playwright/test").Page, label: string) {
  const metrics = await page.evaluate(() => ({
    scrollWidth: document.documentElement.scrollWidth,
    clientWidth: document.documentElement.clientWidth,
  }));
  expect(
    metrics.scrollWidth,
    `Horizontal overflow on ${label}: scrollWidth=${String(metrics.scrollWidth)} > clientWidth=${String(metrics.clientWidth)}`,
  ).toBeLessThanOrEqual(metrics.clientWidth);
}

test.describe("Offline runtime, WCAG 2.2 AA axe-core, 390/320px responsive & keyboard-only", () => {
  test("passes axe-core (0 serious/critical) across 9 pages with 0 cross-origin requests", async ({
    page,
  }) => {
    const guard = await attachSecurityGuard(page);
    const consoleErrors: string[] = [];
    const pageErrors: string[] = [];
    page.on("console", (msg) => {
      if (msg.type() === "error") {
        consoleErrors.push(msg.text());
      }
    });
    page.on("pageerror", (err) => {
      pageErrors.push(err.message);
    });

    // 1. Login page
    await page.goto("/app/login");
    await expect(page.getByRole("heading", { name: "Login Kantor" })).toBeVisible();
    await expectZeroSeriousAxeViolations(page, "/app/login");

    // 2. Triage page (admin_sop)
    await loginViaUi(page, ADMIN_CREDS);
    await expect(page.getByRole("heading", { name: "Mulai Triage SOP" })).toBeVisible();
    await expectZeroSeriousAxeViolations(page, "/app/triage");

    // 3. Basis SOP -> Admin Documents
    await page.getByRole("link", { name: "Basis SOP" }).click();
    await expect(page.getByRole("heading", { name: "Dokumen SOP" })).toBeVisible();
    await expectZeroSeriousAxeViolations(page, "/app/admin/documents");

    // 4. Basis SOP -> Admin Assets
    await page.getByRole("link", { name: "Review Aset" }).click();
    await expect(page.getByRole("heading", { name: "Review Aset" })).toBeVisible();
    await expectZeroSeriousAxeViolations(page, "/app/admin/assets");

    // 5. Basis SOP -> Admin Gaps
    await page.getByRole("link", { name: "SOP-Gap" }).click();
    await expect(page.getByRole("heading", { name: "Gap SOP" })).toBeVisible();
    await expectZeroSeriousAxeViolations(page, "/app/admin/gaps");

    // 6. Admin Audit
    await page.getByRole("link", { name: "Audit Log" }).click();
    await expect(page.getByRole("heading", { name: "Audit Log" })).toBeVisible();
    await expectZeroSeriousAxeViolations(page, "/app/admin/audit");

    // 7. Automation -> Admin Kanban Board (F15)
    await page.getByRole("link", { name: "Automation" }).click();
    await expect(page.getByRole("heading", { name: "Papan Kanban" })).toBeVisible();
    await expectZeroSeriousAxeViolations(page, "/app/admin/board");

    // 8. Automation -> Admin Visual Workflows (F15)
    await page.getByRole("link", { name: "Workflow Visual" }).click();
    await expect(page.getByRole("heading", { name: "Workflow Visual" })).toBeVisible();
    await expectZeroSeriousAxeViolations(page, "/app/admin/workflows");

    // 9. Automation -> Admin Automation, Approvals & Bi-Temporal Memory (F8 + F6 + F7)
    await page.getByRole("link", { name: "Otomasi & Memori" }).click();
    await expect(
      page.getByRole("heading", {
        name: "Otomasi Pengetahuan, Approval Queue & Memori Bi-Temporal",
      }),
    ).toBeVisible();
    await expectZeroSeriousAxeViolations(page, "/app/admin/automation");

    expect(consoleErrors, "Unexpected browser console errors across 9 pages").toEqual([]);
    expect(pageErrors, "Unexpected uncaught page errors across 9 pages").toEqual([]);
    guard.assertClean();
  });

  test("has zero horizontal overflow at 390px and 320px viewports", async ({ page }) => {
    const guard = await attachSecurityGuard(page);
    const consoleErrors: string[] = [];
    const pageErrors: string[] = [];
    page.on("console", (msg) => {
      if (msg.type() === "error") {
        consoleErrors.push(msg.text());
      }
    });
    page.on("pageerror", (err) => {
      pageErrors.push(err.message);
    });

    for (const width of [390, 320]) {
      await page.setViewportSize({ width, height: 844 });
      await page.goto("/app/login");
      await expect(page.getByRole("heading", { name: "Login Kantor" })).toBeVisible();
      await expectNoHorizontalOverflow(page, `/app/login @ ${String(width)}px`);

      await loginViaUi(page, ADMIN_CREDS);
      await expectNoHorizontalOverflow(page, `/app/triage @ ${String(width)}px`);

      await page.getByRole("link", { name: "Basis SOP" }).click();
      await expect(page.getByRole("heading", { name: "Dokumen SOP" })).toBeVisible();
      await expectNoHorizontalOverflow(page, `/app/admin/documents @ ${String(width)}px`);

      await page.getByRole("link", { name: "Audit Log" }).click();
      await expect(page.getByRole("heading", { name: "Audit Log" })).toBeVisible();
      await expectNoHorizontalOverflow(page, `/app/admin/audit @ ${String(width)}px`);

      await page.getByRole("link", { name: "Automation" }).click();
      await expect(page.getByRole("heading", { name: "Papan Kanban" })).toBeVisible();
      await expectNoHorizontalOverflow(page, `/app/admin/board @ ${String(width)}px`);

      await page.getByRole("link", { name: "Workflow Visual" }).click();
      await expect(page.getByRole("heading", { name: "Workflow Visual" })).toBeVisible();
      await expectNoHorizontalOverflow(page, `/app/admin/workflows @ ${String(width)}px`);

      await page.getByRole("link", { name: "Otomasi & Memori" }).click();
      await expect(
        page.getByRole("heading", {
          name: "Otomasi Pengetahuan, Approval Queue & Memori Bi-Temporal",
        }),
      ).toBeVisible();
      await expectNoHorizontalOverflow(page, `/app/admin/automation @ ${String(width)}px`);

      await page.getByRole("button", { name: "Keluar" }).click();
      await expect(page).toHaveURL(/\/app\/login/);
    }

    expect(consoleErrors, "Unexpected browser console errors across 9 pages").toEqual([]);
    expect(pageErrors, "Unexpected uncaught page errors across 9 pages").toEqual([]);
    guard.assertClean();
  });

  test("keyboard-only user can log in and send a triage message", async ({ page }) => {
    const guard = await attachSecurityGuard(page);
    const consoleErrors: string[] = [];
    const pageErrors: string[] = [];
    page.on("console", (msg) => {
      if (msg.type() === "error") {
        consoleErrors.push(msg.text());
      }
    });
    page.on("pageerror", (err) => {
      pageErrors.push(err.message);
    });

    await page.goto("/app/login");
    // Username input receives initial focus on mount.
    await expect(page.getByLabel("Username")).toBeFocused();
    await page.keyboard.type(USER_CREDS.username);
    await page.keyboard.press("Tab");
    await expect(page.getByLabel("Password")).toBeFocused();
    await page.keyboard.type(USER_CREDS.password);
    await page.keyboard.press("Enter");
    await expect(page).toHaveURL(/\/app\/triage/);
    await closeOpenSessions(page);

    // Start an EBIS session via keyboard focus + Enter.
    const ebisButton = page.getByRole("button", { name: "EBIS", exact: true });
    await ebisButton.focus();
    await page.keyboard.press("Enter");
    const startButton = page.getByRole("button", { name: "Mulai sesi" });
    await startButton.focus();
    await page.keyboard.press("Enter");
    await expect(page).toHaveURL(/\/app\/triage\/.+/);

    // Focus composer and send with Enter.
    const composer = page.getByLabel("Pesan triage");
    await composer.focus();
    await page.keyboard.type("Test keyboard-only triage EBIS");
    await page.keyboard.press("Enter");
    await expect(page.getByRole("log")).toContainText("Test keyboard-only triage EBIS");
    await expect(composer).toBeEnabled({ timeout: 25_000 });
    await expectZeroSeriousAxeViolations(page, "/app/triage (active session)");

    await closeOpenSessions(page);
    expect(consoleErrors, "Unexpected browser console errors across 9 pages").toEqual([]);
    expect(pageErrors, "Unexpected uncaught page errors across 9 pages").toEqual([]);
    guard.assertClean();
  });
});
