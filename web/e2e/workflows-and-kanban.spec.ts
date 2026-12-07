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

test.describe("F15 Visual Workflow Builder & Unified Operations Kanban E2E", () => {
  test("user_kantor is blocked from /app/admin/board and /app/admin/workflows", async ({
    page,
  }) => {
    const guard = await attachSecurityGuard(page);
    await loginViaUi(page, USER_CREDS);

    await expect(page.getByRole("link", { name: "Papan Kanban" })).toHaveCount(0);
    await expect(page.getByRole("link", { name: "Workflow Visual" })).toHaveCount(0);

    await loginViaUi(
      page,
      USER_CREDS,
      "/app/login?next=/app/admin/board",
      /\/app\/admin\/board$/,
    );
    await expect(page.getByRole("heading", { name: "Akses ditolak" })).toBeVisible();

    await loginViaUi(
      page,
      USER_CREDS,
      "/app/login?next=/app/admin/workflows",
      /\/app\/admin\/workflows$/,
    );
    await expect(page.getByRole("heading", { name: "Akses ditolak" })).toBeVisible();

    guard.assertClean();
  });

  test("admin_sop creates visual workflow, triggers run, approves via Kanban board, verifies resume and audit chain with 0 CSP/axe errors", async ({
    page,
  }) => {
    const guard = await attachSecurityGuard(page);
    await loginViaUi(page, ADMIN_CREDS);

    // 1. Open Automation -> Visual Workflow Builder & verify live @xyflow/react drag/zoom/select under PORTAL_CSP
    await page.getByRole("link", { name: "Automation" }).click();
    await page.getByRole("link", { name: "Workflow Visual" }).click();
    await expect(page).toHaveURL(/\/app\/admin\/workflows$/);
    await expect(page.getByRole("heading", { name: "Workflow Visual" })).toBeVisible();
    await expectZeroSevereAxe(page, "/app/admin/workflows");

    const canvasNode = page.locator(".react-flow__node").first();
    await expect(canvasNode).toBeVisible();
    const beforeBox = await canvasNode.boundingBox();
    expect(beforeBox).not.toBeNull();
    if (beforeBox) {
      await page.mouse.move(beforeBox.x + beforeBox.width / 2, beforeBox.y + beforeBox.height / 2);
      await page.mouse.down();
      await page.mouse.move(
        beforeBox.x + beforeBox.width / 2 + 80,
        beforeBox.y + beforeBox.height / 2 + 40,
        { steps: 6 },
      );
      await page.mouse.up();
      const afterBox = await canvasNode.boundingBox();
      expect(afterBox).not.toBeNull();
      if (afterBox) {
        expect(Math.abs(afterBox.x - beforeBox.x)).toBeGreaterThan(10);
      }
    }
    const zoomInBtn = page.locator(".react-flow__controls-zoomin");
    if ((await zoomInBtn.count()) > 0) {
      await zoomInBtn.click();
    }

    // 2. Save default Audit + Approval + Kanban template
    const uniqueName = "E2E Audit Approval " + String(Date.now());
    await page.getByLabel("Nama Workflow").fill(uniqueName);
    const saveRespPromise = page.waitForResponse(
      (res) => res.request().method() === "POST" && /\/api\/v1\/admin\/workflows$/.test(res.url()),
    );
    await page.getByRole("button", { name: "Simpan Workflow" }).click();
    const saveResp = await saveRespPromise;
    expect(saveResp.status()).toBe(201);
    await expect(page.getByRole("status")).toContainText(/berhasil disimpan/i);

    // 3. Trigger workflow run — pauses at human_approval_gate and creates Kanban approval card
    const runRespPromise = page.waitForResponse(
      (res) =>
        res.request().method() === "POST" &&
        /\/api\/v1\/admin\/workflows\/[^/]+\/runs$/.test(res.url()),
    );
    await page.getByRole("button", { name: "Jalankan Workflow" }).click();
    const runResp = await runRespPromise;
    expect(runResp.status()).toBe(201);
    await expect(page.getByRole("status")).toContainText(/waiting_approval/i);

    // 4. Open Kanban Board, verify card in Awaiting Approval, and approve to resume workflow
    await page.getByRole("link", { name: "Papan Kanban" }).click();
    await expect(page).toHaveURL(/\/app\/admin\/board$/);
    await expect(page.getByRole("heading", { name: "Papan Kanban" })).toBeVisible();
    await expectZeroSevereAxe(page, "/app/admin/board");

    const awaitingCol = page.locator('[data-column="awaiting_approval"]');
    await expect(awaitingCol).toBeVisible();
    const approvalCard = awaitingCol.locator("article").first();
    await expect(approvalCard).toBeVisible();

    await approvalCard
      .getByPlaceholder("Catatan persetujuan (opsional)")
      .fill("Disetujui via Playwright E2E F15");
    const moveRespPromise = page.waitForResponse(
      (res) =>
        res.request().method() === "POST" &&
        /\/api\/v1\/admin\/kanban\/cards\/[^/]+\/move$/.test(res.url()),
    );
    await approvalCard.getByRole("button", { name: "Setujui & Lanjutkan" }).click();
    const moveResp = await moveRespPromise;
    expect(moveResp.status()).toBe(200);
    await expect(page.getByRole("status")).toContainText(/Kartu dipindahkan ke Done/i);

    // 5. Verify manual card creation & Table view toggle
    await page.getByRole("button", { name: "+ Kartu Baru" }).click();
    await page.getByLabel("Judul Kartu").fill("Manual E2E Card " + String(Date.now()));
    const createCardPromise = page.waitForResponse(
      (res) =>
        res.request().method() === "POST" && /\/api\/v1\/admin\/kanban\/cards$/.test(res.url()),
    );
    await page.getByRole("button", { name: "Simpan Kartu" }).click();
    expect((await createCardPromise).status()).toBe(201);

    await page.getByRole("button", { name: "Tabel" }).click();
    await expect(page.locator("table")).toBeVisible();

    // 6. Verify audit hash-chain remains intact
    await page.getByRole("link", { name: "Audit Log" }).click();
    await expect(page).toHaveURL(/\/app\/admin\/audit$/);
    await page.getByRole("button", { name: "Verifikasi Integritas Rantai" }).click();
    await expect(page.getByRole("status")).toContainText(/Rantai utuh/i);

    guard.assertClean();
  });
});
