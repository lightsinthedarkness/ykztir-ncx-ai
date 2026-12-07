import { expect, test } from "@playwright/test";
import {
  ADMIN_CREDS,
  attachSecurityGuard,
  loginViaUi,
  USER_CREDS,
} from "./helpers";

test.describe("Phase 3 Admin Automation, Approvals Queue, Hermes Skills & Bi-Temporal Memory E2E", () => {
  test("user_kantor is blocked from /app/admin/automation", async ({ page }) => {
    const guard = await attachSecurityGuard(page);
    await loginViaUi(page, USER_CREDS);

    await expect(page.getByRole("link", { name: "Automation" })).toHaveCount(0);

    await loginViaUi(
      page,
      USER_CREDS,
      "/app/login?next=/app/admin/automation",
      /\/app\/admin\/automation$/,
    );
    await expect(page.getByRole("heading", { name: "Akses ditolak" })).toBeVisible();

    guard.assertClean();
  });

  test("admin_sop triggers non-DB automation, reviews approval draft & skill proposal, inspects F7 memory, and verifies audit chain", async ({
    page,
  }) => {
    const guard = await attachSecurityGuard(page);
    await loginViaUi(page, ADMIN_CREDS);

    await page.getByRole("link", { name: "Automation" }).click();
    await page.getByRole("link", { name: "Otomasi & Memori" }).click();
    await expect(page).toHaveURL(/\/app\/admin\/automation$/);
    await expect(
      page.getByRole("heading", {
        name: "Otomasi Pengetahuan, Approval Queue & Memori Bi-Temporal",
      }),
    ).toBeVisible();

    // F7 Bi-Temporal Memory KPIs & Provenance Episodes rendered from live PostgreSQL.
    const memorySection = page.getByRole("region", { name: "Status Memori Bi-Temporal" });
    await expect(memorySection).toContainText("postgres");
    await expect(memorySection).toContainText("Offline PG");

    const episodesSection = page.getByRole("region", { name: "Episode Memori Bi-Temporal Terbaru" });
    await expect(episodesSection.locator("tbody tr").first()).not.toContainText(
      "Belum ada episode provenance tercatat.",
    );

    // F8 Non-DB Automation: daemon scheduled runs visible + manual admin trigger succeeds.
    const automationSection = page.getByRole("region", { name: "Otomasi Pengetahuan Non-DB" });
    await expect(automationSection).toContainText("scheduled_daemon");

    const runResponsePromise = page.waitForResponse(
      (res) =>
        res.request().method() === "POST" && /\/api\/v1\/admin\/automation\/runs$/.test(res.url()),
    );
    await page.getByRole("button", { name: "Jalankan Draft Laporan Periodik" }).click();
    const runResponse = await runResponsePromise;
    expect(runResponse.status()).toBe(201);
    await expect(page.getByRole("status")).toContainText(/Draft Laporan Periodik selesai/i);
    await expect(automationSection).toContainText("manual_admin");

    // F8 Approvals Queue: approve a pending draft with a review note & verify via filter.
    const approvalsSection = page.getByRole("region", { name: "Antrean Persetujuan Otomasi" });
    const firstApprovalCard = approvalsSection.locator("article").first();
    await expect(firstApprovalCard).toBeVisible();

    const approvalNote = "Diverifikasi via Playwright E2E live stack";
    await firstApprovalCard.getByPlaceholder("Catatan review (opsional)").fill(approvalNote);

    let capturedApprovalBody: Record<string, unknown> | null = null;
    page.on("request", (req) => {
      if (
        req.method() === "POST" &&
        /\/api\/v1\/admin\/automation\/approvals\/[^/]+\/review$/.test(req.url())
      ) {
        capturedApprovalBody = JSON.parse(req.postData() ?? "{}") as Record<string, unknown>;
      }
    });

    const approveDraftPromise = page.waitForResponse(
      (res) =>
        res.request().method() === "POST" &&
        /\/api\/v1\/admin\/automation\/approvals\/[^/]+\/review$/.test(res.url()),
    );
    await firstApprovalCard.getByRole("button", { name: "Setujui Draft" }).click();
    const approveDraftResponse = await approveDraftPromise;
    expect(approveDraftResponse.status()).toBe(200);
    expect(capturedApprovalBody).toEqual({
      decision: "approved",
      review_note: approvalNote,
    });
    await expect(page.getByRole("status")).toContainText(/Draft otomasi disetujui/i);

    // Filter to approved and verify persisted review note from PostgreSQL.
    await page.getByLabel("Filter status").selectOption("approved");
    await expect(approvalsSection).toContainText(approvalNote);

    // F6 Hermes Skill Proposals: approve a benchmark-passed pending_approval proposal.
    const proposalsSection = page.getByRole("region", { name: "Usulan Perbaikan Skill Hermes" });
    const proposalCard = proposalsSection.locator("article").first();
    await expect(proposalCard).toBeVisible();
    const approveSkillButton = proposalCard.getByRole("button", { name: "Setujui Skill" });
    await expect(approveSkillButton).toBeEnabled();

    await proposalCard
      .getByPlaceholder("Catatan review skill (opsional)")
      .fill("Benchmark lulus, disetujui E2E");
    const reviewProposalPromise = page.waitForResponse(
      (res) =>
        res.request().method() === "POST" &&
        /\/api\/v1\/admin\/skill-proposals\/[^/]+\/review$/.test(res.url()),
    );
    await approveSkillButton.click();
    const reviewProposalResponse = await reviewProposalPromise;
    expect(reviewProposalResponse.status()).toBe(200);
    await expect(page.getByRole("status")).toContainText(/berstatus approved/i);

    // Advisory-only / Zero-DB guard: zero prod execution buttons anywhere.
    await expect(
      page.getByRole("button", { name: /execute|jalankan sekarang|run query/i }),
    ).toHaveCount(0);

    // Audit hash-chain remains intact after automation triggers and human reviews.
    await page.getByRole("link", { name: "Audit Log" }).click();
    await expect(page).toHaveURL(/\/app\/admin\/audit$/);
    await page.getByRole("button", { name: "Verifikasi Integritas Rantai" }).click();
    await expect(page.getByRole("status")).toContainText(/Rantai utuh/i);

    guard.assertClean();
  });
});
