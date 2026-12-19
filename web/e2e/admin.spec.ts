import AxeBuilder from "@axe-core/playwright";
import { expect, test } from "@playwright/test";
import {
  ADMIN_CREDS,
  attachSecurityGuard,
  loginViaUi,
  USER_CREDS,
} from "./helpers";

test.describe("Admin RBAC, Asset Review and Audit Hash-Chain E2E", () => {
  test("user_kantor is blocked from /app/admin/documents", async ({ page }) => {
    const guard = await attachSecurityGuard(page);
    await loginViaUi(page, USER_CREDS);

    await expect(page.getByRole("link", { name: "Dokumen SOP" })).toHaveCount(0);
    // Memory-only tokens (D1): direct reload clears token and redirects to login.
    await page.goto("/app/admin/documents");
    await expect(page).toHaveURL(/\/app\/login/);

    await loginViaUi(
      page,
      USER_CREDS,
      "/app/login?next=/app/admin/documents",
      /\/app\/admin\/documents$/,
    );
    await expect(page.getByRole("heading", { name: "Akses ditolak" })).toBeVisible();

    guard.assertClean();
  });

  test("admin_sop approves pending asset with wire 'approved' and verifies audit chain (200 & 500)", async ({
    page,
  }) => {
    const guard = await attachSecurityGuard(page);
    await loginViaUi(page, ADMIN_CREDS);

    // Navigate to Asset Review Queue via Basis SOP -> Review Aset nav links (keeps in-memory D1 token).
    await page.getByRole("link", { name: "Basis SOP" }).click();
    await page.getByRole("link", { name: "Review Aset" }).click();
    await expect(page).toHaveURL(/\/app\/admin\/assets$/);
    await expect(page.getByRole("heading", { name: "Review Aset" })).toBeVisible();

    const approveButton = page.getByRole("button", { name: /^Setujui / }).first();
    await expect(approveButton).toBeVisible();

    // Capture exact wire payload AND assert 200 OK response + UI update.
    let capturedBody: Record<string, unknown> | null = null;
    page.on("request", (req) => {
      if (req.method() === "POST" && /\/api\/v1\/admin\/assets\/[^/]+\/review$/.test(req.url())) {
        capturedBody = JSON.parse(req.postData() ?? "{}") as Record<string, unknown>;
      }
    });

    const reviewResponsePromise = page.waitForResponse(
      (res) =>
        res.request().method() === "POST" &&
        /\/api\/v1\/admin\/assets\/[^/]+\/review$/.test(res.url()),
    );
    await approveButton.click();
    const reviewResponse = await reviewResponsePromise;
    expect(reviewResponse.status()).toBe(200);
    const reviewBody = (await reviewResponse.json()) as {
      review_status?: string;
      caption_indexed?: boolean;
    };
    expect(reviewBody.review_status).toBe("approved");
    expect(capturedBody).toEqual({ decision: "approved" });
    await expect(page.getByRole("alert")).toHaveCount(0);
    await expect(page.getByRole("status")).toContainText(
      reviewBody.caption_indexed === false
        ? /disetujui\. Caption tidak diindeks pada tinjauan ini\./i
        : /ditandai approved/i,
    );

    // Navigate to Audit Log and verify hash-chain (200 OK path).
    await page.getByRole("link", { name: "Audit Log" }).click();
    await expect(page).toHaveURL(/\/app\/admin\/audit$/);
    await expect(page.getByRole("heading", { name: "Audit Log" })).toBeVisible();

    const verifyButton = page.getByRole("button", { name: "Verifikasi Integritas Rantai" });
    await verifyButton.click();
    await expect(page.getByRole("status")).toContainText(/Rantai utuh/i);

    // Intercept once to verify 500 AUDIT_CHAIN_BROKEN with error.details rendering.
    await page.route(
      "**/api/v1/admin/audit/verify*",
      async (route) => {
        await route.fulfill({
          status: 500,
          contentType: "application/json",
          headers: { "x-request-id": "e2e-req-broken" },
          body: JSON.stringify({
            error: {
              code: "AUDIT_CHAIN_BROKEN",
              message: "Rantai hash audit terputus pada sequence 42.",
              request_id: "e2e-req-broken",
              details: { first_broken_seq: 42, checked: 50 },
            },
          }),
        });
      },
      { times: 1 },
    );

    await verifyButton.click();
    const alert = page.getByRole("alert").filter({ hasText: /Rantai audit rusak/i });
    await expect(alert).toBeVisible();
    await expect(alert).toContainText("42");
    await expect(alert).toContainText("50");
    await expect(alert).toContainText("e2e-req-broken");
    await expect(page.getByRole("button", { name: /perbaiki|repair/i })).toHaveCount(0);

    guard.assertClean();
  });
});

test("admin_assets_queue_desktop_mobile_390px_and_axe_a11y", async ({ page }) => {
  const guard = await attachSecurityGuard(page);
  const asset = {
    asset_id: "fixture-active", doc_id: "fixture-sop", doc_version: 1,
    mime_type: "image/png", content_sha256: "a".repeat(64), caption: "Diagram sintetis",
    section_heading: "Diagram", review_status: "pending_review",
    doc_is_archived: false, is_active_version: true,
  };
  await page.route(/\/api\/v1\/admin\/assets(?:\?.*)?$/, async (route) => {
    const archived = new URL(route.request().url()).searchParams.get("include_archived") === "true";
    const items = archived
      ? [asset, { ...asset, asset_id: "fixture-archive", doc_id: "old", doc_is_archived: true }]
      : [asset];
    await route.fulfill({ json: { items, next_cursor: null, total_matching: items.length } });
  });
  await page.route("**/api/v1/admin/assets/fixture-*/preview", async (route) => {
    await route.fulfill({
      contentType: "image/png",
      body: Buffer.from("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=", "base64"),
    });
  });
  await loginViaUi(page, ADMIN_CREDS, "/app/login?next=/app/admin/assets", /\/app\/admin\/assets$/);
  for (const width of [1280, 390]) {
    await page.setViewportSize({ width, height: 844 });
    const box = page.getByRole("checkbox", { name: "Sertakan dokumen arsip" });
    await expect(box).not.toBeChecked();
    await expect(page.getByText("Menampilkan 1 dari 1 aset")).toBeVisible();
    await expect(page.getByText("Dokumen Arsip", { exact: true })).toHaveCount(0);
    await box.check();
    await expect(page.getByText("Menampilkan 2 dari 2 aset")).toBeVisible();
    await expect(page.getByText("Dokumen Arsip", { exact: true })).toBeVisible();
    await page.getByRole("button", { name: /Perbesar pratinjau fixture-archive/ }).scrollIntoViewIfNeeded();
    await expect(page.getByRole("img", { name: "Diagram" })).toHaveCount(2);
    expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(width);
    const result = await new AxeBuilder({ page })
      .withTags(["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"]).analyze();
    expect(result.violations.filter((v) => v.impact === "serious" || v.impact === "critical")).toEqual([]);
    await box.uncheck();
    await expect(page.getByText("Menampilkan 1 dari 1 aset")).toBeVisible();
  }
  guard.assertClean();
});
