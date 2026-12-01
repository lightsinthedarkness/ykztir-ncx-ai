import { expect, test } from "@playwright/test";
import {
  attachSecurityGuard,
  closeOpenSessions,
  loginViaUi,
  USER_CREDS,
} from "./helpers";

test.describe("Login safety and 4-stage Triage E2E", () => {
  test("rejects open-redirect ?next=//evil.com and ?next=javascript: safely", async ({ page }) => {
    const guard = await attachSecurityGuard(page);

    await loginViaUi(page, USER_CREDS, "/app/login?next=//evil.com/phish");
    await expect(page).toHaveURL(/\/app\/triage$/);

    await page.getByRole("button", { name: "Keluar" }).click();
    await expect(page).toHaveURL(/\/app\/login/);

    await loginViaUi(page, USER_CREDS, "/app/login?next=javascript:alert(1)");
    await expect(page).toHaveURL(/\/app\/triage$/);

    guard.assertClean();
  });

  test("user_kantor completes EBIS triage to VERDICT, opens Handover modal and copies Markdown", async ({
    page,
  }) => {
    const guard = await attachSecurityGuard(page);
    await loginViaUi(page, USER_CREDS);
    await closeOpenSessions(page);

    // Guided empty state -> pick EBIS -> start session.
    await page.getByRole("button", { name: "EBIS", exact: true }).click();
    await page.getByRole("button", { name: "Mulai sesi" }).click();
    await expect(page).toHaveURL(/\/app\/triage\/.+/);

    const composer = page.getByLabel("Pesan triage");
    await expect(composer).toBeVisible();

    // Turn 1: INTERVIEW -> ANALYZE (complete EBIS Production symptom + error code).
    await composer.fill(
      "Segmen EBIS di Production gagal login OHS setelah update sertifikat, muncul ORA-01017 invalid username/password.",
    );
    await page.getByRole("button", { name: "Kirim" }).click();
    await expect(page.getByRole("log")).toContainText("ORA-01017");
    await expect(composer).toBeEnabled({ timeout: 25_000 });

    // Turn 2: ANALYZE -> CONFIRM.
    await composer.fill("Lanjutkan analisa OHS Production.");
    await page.getByRole("button", { name: "Kirim" }).click();
    await expect(page.getByRole("log")).toContainText("Lanjutkan analisa OHS Production.");
    await expect(composer).toBeEnabled({ timeout: 25_000 });

    // Turn 3: CONFIRM -> VERDICT.
    await composer.fill("Ya, analisa sudah sesuai.");
    await page.getByRole("button", { name: "Kirim" }).click();
    await expect(page.getByRole("log")).toContainText("Ya, analisa sudah sesuai.");
    await expect(composer).toBeEnabled({ timeout: 25_000 });

    // Handover button becomes active at VERDICT.
    const handoverButton = page.getByRole("button", { name: "Buat Handover Note" });
    await expect(handoverButton).toBeEnabled({ timeout: 10_000 });
    await handoverButton.click();

    const dialog = page.getByRole("dialog");
    await expect(dialog).toBeVisible();
    const copyButton = dialog.getByRole("button", { name: "Salin Markdown" });
    await expect(copyButton).toBeVisible();
    await copyButton.click();
    await expect(dialog.getByRole("status")).toContainText("Tersalin");

    // Advisory-only check: zero execute/run buttons anywhere on the page.
    await expect(
      page.getByRole("button", { name: /execute|jalankan sekarang|run query/i }),
    ).toHaveCount(0);

    await page.keyboard.press("Escape");
    await expect(dialog).toBeHidden();

    // Deterministically clean up the test session before teardown.
    await closeOpenSessions(page);

    guard.assertClean();
  });
});
