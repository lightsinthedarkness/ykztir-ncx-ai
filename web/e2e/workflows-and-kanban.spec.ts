import AxeBuilder from "@axe-core/playwright";
import { expect, test } from "@playwright/test";
import type { APIRequestContext, Page } from "@playwright/test";
import {
  ADMIN_CREDS,
  attachSecurityGuard,
  loginViaUi,
  USER_CREDS,
} from "./helpers";

async function expectZeroSevereAxe(page: Page, label: string) {
  const results = await new AxeBuilder({ page })
    .withTags(["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"])
    .analyze();
  const severe = results.violations.filter(
    (v) => v.impact === "critical" || v.impact === "serious",
  );
  expect(severe, `Axe violations on ${label}: ${JSON.stringify(severe, null, 2)}`).toEqual([]);
}

async function loginApiToken(
  request: APIRequestContext,
  creds: { username: string; password: string },
): Promise<string> {
  const res = await request.post("/api/v1/auth/login", { data: creds });
  expect(res.status()).toBe(200);
  const body = (await res.json()) as { access_token?: string };
  expect(typeof body.access_token).toBe("string");
  return body.access_token as string;
}

async function logoutApiToken(request: APIRequestContext, token: string): Promise<void> {
  await request.post("/api/v1/auth/logout", {
    headers: { Authorization: `Bearer ${token}` },
  });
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
    await expect(page.locator('div[role="status"]')).toContainText(/Kartu dipindahkan ke Done/i);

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

  test("admin_sop performs full manual Kanban card CRUD: create, edit title/priority, move across columns, filter, toggle Board/Table view, and archive", async ({
    page,
    request,
  }) => {
    const guard = await attachSecurityGuard(page);
    await loginViaUi(page, ADMIN_CREDS);
    await page.getByRole("link", { name: "Automation" }).click();
    await expect(page).toHaveURL(/\/app\/admin\/board$/);
    await expect(page.getByRole("heading", { name: "Papan Kanban" })).toBeVisible();

    const suffix = String(Date.now());
    const initialTitle = "QA CRUD Card " + suffix;
    const editedTitle = "QA CRUD Edited " + suffix;

    // 1. Create manual card in backlog with high priority
    await page.getByRole("button", { name: "+ Kartu Baru" }).click();
    await page.getByLabel("Judul Kartu").fill(initialTitle);
    await page.getByLabel("Deskripsi").fill("Deskripsi kartu manual E2E");
    await page.getByLabel("Jenis", { exact: true }).selectOption("manual");
    await page.getByLabel("Prioritas Kartu").selectOption("high");

    const createPromise = page.waitForResponse(
      (res) =>
        res.request().method() === "POST" && /\/api\/v1\/admin\/kanban\/cards$/.test(res.url()),
    );
    await page.getByRole("button", { name: "Simpan Kartu" }).click();
    const createResp = await createPromise;
    expect(createResp.status()).toBe(201);
    const createdCard = (await createResp.json()) as { card_id: string };
    expect(createdCard.card_id).toBeTruthy();

    const backlogCol = page.locator('[data-column="backlog"]');
    await expect(backlogCol).toContainText(initialTitle);

    // 2. Edit title & priority via PATCH API and verify reload renders updated card
    const token = await loginApiToken(request, ADMIN_CREDS);
    try {
      const patchResp = await request.patch(
        `/api/v1/admin/kanban/cards/${encodeURIComponent(createdCard.card_id)}`,
        {
          headers: { Authorization: `Bearer ${token}` },
          data: { title: editedTitle, priority: "urgent" },
        },
      );
      expect(patchResp.status()).toBe(200);
    } finally {
      await logoutApiToken(request, token);
    }

    const reloadPromise = page.waitForResponse(
      (res) =>
        res.request().method() === "GET" && /\/api\/v1\/admin\/kanban\/cards/.test(res.url()),
    );
    await page.getByRole("button", { name: "Muat Ulang" }).click();
    expect((await reloadPromise).status()).toBe(200);
    await expect(backlogCol).toContainText(editedTitle);
    await expect(backlogCol.locator("article", { hasText: editedTitle })).toContainText("Mendesak");

    // 3. Move across backlog -> in_progress -> awaiting_approval -> blocked_failed -> done
    const transitions: Array<{ buttonName: string; targetCol: string }> = [
      { buttonName: "Pindah ke In Progress untuk " + editedTitle, targetCol: "in_progress" },
      {
        buttonName: "Pindah ke Awaiting Approval untuk " + editedTitle,
        targetCol: "awaiting_approval",
      },
      {
        buttonName: "Pindah ke Blocked / Failed untuk " + editedTitle,
        targetCol: "blocked_failed",
      },
      { buttonName: "Pindah ke Done untuk " + editedTitle, targetCol: "done" },
    ];

    for (const step of transitions) {
      const movePromise = page.waitForResponse(
        (res) =>
          res.request().method() === "POST" &&
          /\/api\/v1\/admin\/kanban\/cards\/[^/]+\/move$/.test(res.url()),
      );
      await page.getByRole("button", { name: step.buttonName }).click();
      expect((await movePromise).status()).toBe(200);
      await expect(page.locator(`[data-column="${step.targetCol}"]`)).toContainText(editedTitle);
    }

    // 4. Filter by kind & priority
    await page.getByLabel("Jenis Kartu").selectOption("manual");
    await page.getByLabel("Prioritas").selectOption("urgent");
    await expect(page.locator('[data-column="done"]')).toContainText(editedTitle);

    await page.getByLabel("Prioritas").selectOption("low");
    await expect(page.locator('[data-column="done"]')).not.toContainText(editedTitle);

    await page.getByLabel("Jenis Kartu").selectOption("");
    await page.getByLabel("Prioritas").selectOption("");
    await expect(page.locator('[data-column="done"]')).toContainText(editedTitle);

    // 5. Toggle Board / Table view
    await page.getByRole("button", { name: "Tabel" }).click();
    const tableRow = page.locator("table tbody tr", { hasText: editedTitle });
    await expect(tableRow).toBeVisible();
    await expect(tableRow).toContainText("Done");
    await expect(tableRow).toContainText("Mendesak");

    await page.getByRole("button", { name: "Papan Kanban" }).click();
    await expect(page.locator('[data-column="done"]')).toContainText(editedTitle);

    // 6. Archive card
    const archivePromise = page.waitForResponse(
      (res) =>
        res.request().method() === "POST" &&
        /\/api\/v1\/admin\/kanban\/cards\/[^/]+\/archive$/.test(res.url()),
    );
    await page.getByRole("button", { name: "Arsipkan " + editedTitle }).click();
    expect((await archivePromise).status()).toBe(200);
    await expect(page.locator('div[role="status"]')).toContainText(/Kartu diarsipkan/i);
    await expect(page.locator('[data-column="done"]')).not.toContainText(editedTitle);

    guard.assertClean();
  });

  test("Kanban validation & error guards reject empty title, invalid priority, and reserved card kinds", async ({
    page,
    request,
  }) => {
    const guard = await attachSecurityGuard(page);
    await loginViaUi(page, ADMIN_CREDS);
    await page.getByRole("link", { name: "Automation" }).click();
    await expect(page).toHaveURL(/\/app\/admin\/board$/);
    await expect(page.getByRole("heading", { name: "Papan Kanban" })).toBeVisible();

    // UI guard: empty or whitespace-only title disables submit button; reserved kinds excluded from select
    await page.getByRole("button", { name: "+ Kartu Baru" }).click();
    const saveBtn = page.getByRole("button", { name: "Simpan Kartu" });
    await expect(saveBtn).toBeDisabled();

    await page.getByLabel("Judul Kartu").fill("     ");
    await expect(saveBtn).toBeDisabled();

    const kindValues = await page
      .locator("#kanban-new-kind option")
      .evaluateAll((opts) => opts.map((o) => (o as HTMLOptionElement).value));
    expect(kindValues).not.toContain("approval");
    expect(kindValues).not.toContain("dead_letter");

    // API guards: empty title, reserved kinds, and invalid priority rejected with 400/422
    const token = await loginApiToken(request, ADMIN_CREDS);
    try {
      const headers = { Authorization: `Bearer ${token}` };

      const emptyTitleResp = await request.post("/api/v1/admin/kanban/cards", {
        headers,
        data: { title: "   " },
      });
      expect(emptyTitleResp.status()).toBe(400);

      const approvalKindResp = await request.post("/api/v1/admin/kanban/cards", {
        headers,
        data: { title: "Forbidden Approval Card", card_kind: "approval" },
      });
      expect([400, 422]).toContain(approvalKindResp.status());

      const deadLetterKindResp = await request.post("/api/v1/admin/kanban/cards", {
        headers,
        data: { title: "Forbidden Dead-Letter Card", card_kind: "dead_letter" },
      });
      expect([400, 422]).toContain(deadLetterKindResp.status());

      const invalidPriorityResp = await request.post("/api/v1/admin/kanban/cards", {
        headers,
        data: { title: "Invalid Priority Card", priority: "super_critical_invalid" },
      });
      expect([400, 422]).toContain(invalidPriorityResp.status());
    } finally {
      await logoutApiToken(request, token);
    }

    guard.assertClean();
  });

  test("admin_sop triggers Quick-Trigger Automation (Audit SOP, Cek Konsistensi, Draft Laporan) from Kanban board", async ({
    page,
  }) => {
    const guard = await attachSecurityGuard(page);
    await loginViaUi(page, ADMIN_CREDS);
    await page.getByRole("link", { name: "Automation" }).click();
    await expect(page).toHaveURL(/\/app\/admin\/board$/);
    await expect(page.getByRole("heading", { name: "Papan Kanban" })).toBeVisible();

    const autoBar = page.getByRole("region", { name: "Pemicu Cepat Otomasi" });
    await expect(autoBar).toBeVisible();

    const triggers = [
      { label: "Audit SOP", expectedKind: "sop_freshness_audit" },
      { label: "Cek Konsistensi", expectedKind: "knowledge_consistency_sync" },
      { label: "Draft Laporan", expectedKind: "periodic_triage_report_draft" },
    ] as const;

    for (const item of triggers) {
      let sentWorkflowKind: string | null = null;
      const runPromise = page.waitForResponse((res) => {
        if (
          res.request().method() === "POST" &&
          /\/api\/v1\/admin\/automation\/runs$/.test(res.url())
        ) {
          const parsed = JSON.parse(res.request().postData() ?? "{}") as {
            workflow_kind?: string;
          };
          sentWorkflowKind = parsed.workflow_kind ?? null;
          return true;
        }
        return false;
      });
      await autoBar.getByRole("button", { name: new RegExp(item.label) }).click();
      const runResp = await runPromise;
      expect([200, 201]).toContain(runResp.status());
      expect(sentWorkflowKind).toBe(item.expectedKind);
      await expect(page.locator('div[role="status"]')).toContainText(
        new RegExp("Otomasi " + item.label + " dipicu", "i"),
      );
    }

    guard.assertClean();
  });

  test("admin_sop interacts with Split AI Assistant pane (BoardAssistantPane) using card context", async ({
    page,
  }) => {
    const guard = await attachSecurityGuard(page);
    await loginViaUi(page, ADMIN_CREDS);
    await page.getByRole("link", { name: "Automation" }).click();
    await expect(page).toHaveURL(/\/app\/admin\/board$/);
    await expect(page.getByRole("heading", { name: "Papan Kanban" })).toBeVisible();

    const cardTitle = "QA AI Pane Card " + String(Date.now());
    await page.getByRole("button", { name: "+ Kartu Baru" }).click();
    await page.getByLabel("Judul Kartu").fill(cardTitle);
    await page.getByLabel("Deskripsi").fill("Perlu ringkasan SOP tindak lanjut");
    const createPromise = page.waitForResponse(
      (res) =>
        res.request().method() === "POST" && /\/api\/v1\/admin\/kanban\/cards$/.test(res.url()),
    );
    await page.getByRole("button", { name: "Simpan Kartu" }).click();
    expect((await createPromise).status()).toBe(201);

    // Open Split AI Assistant Pane bound to the card
    await page.getByRole("button", { name: "Tanya AI untuk " + cardTitle }).click();
    const assistantPane = page.getByRole("complementary", { name: "Panel Asisten AI Kanban" });
    await expect(assistantPane).toBeVisible();
    await expect(assistantPane).toContainText("Konteks Kartu Aktif");
    await expect(assistantPane).toContainText(cardTitle);
    await expect(
      assistantPane.getByRole("button", { name: "Ringkas & Saran Tindakan" }),
    ).toBeVisible();
    await expect(assistantPane.getByRole("button", { name: "Checklist Review" })).toBeVisible();

    // Composer guard: empty send disabled, typing enables Kirim
    const sendBtn = assistantPane.getByRole("button", { name: "Kirim" });
    await expect(sendBtn).toBeDisabled();
    await assistantPane.locator("#kanban-ai-prompt").fill("Ringkas langkah SOP kartu ini.");
    await expect(sendBtn).toBeEnabled();

    // Submit message -> creates GENERAL session and streams assistant reply
    const sessionCreatePromise = page.waitForResponse(
      (res) => res.request().method() === "POST" && /\/api\/v1\/sessions$/.test(res.url()),
    );
    await sendBtn.click();
    expect((await sessionCreatePromise).status()).toBe(201);

    const chatLog = assistantPane.getByRole("log", { name: "Percakapan AI Kanban" });
    await expect(chatLog).toContainText("Ringkas langkah SOP kartu ini.");
    await expect(chatLog.getByText("Asisten", { exact: true })).toBeVisible({ timeout: 30_000 });

    // Clear active card context & close assistant pane
    await assistantPane.getByRole("button", { name: "Lepas" }).click();
    await expect(assistantPane).not.toContainText("Konteks Kartu Aktif");

    await assistantPane.getByRole("button", { name: "Tutup asisten AI" }).click();
    await expect(assistantPane).toHaveCount(0);

    // Cleanup: archive temporary card
    const archivePromise = page.waitForResponse(
      (res) =>
        res.request().method() === "POST" &&
        /\/api\/v1\/admin\/kanban\/cards\/[^/]+\/archive$/.test(res.url()),
    );
    await page.getByRole("button", { name: "Arsipkan " + cardTitle }).click();
    expect((await archivePromise).status()).toBe(200);

    guard.assertClean();
  });
});
