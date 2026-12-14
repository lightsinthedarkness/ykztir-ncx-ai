import { expect, test } from "@playwright/test";
import type { Page } from "@playwright/test";
import { attachSecurityGuard } from "./helpers";

interface MockChatState {
  sessionId: string;
  stage: "INTERVIEW" | "ANALYZE" | "CONFIRM" | "VERDICT";
  verdictKind: "grounded" | "no_sop_match" | null;
  messages: Array<{
    turn_index: number;
    role: string;
    content: string;
    citations: unknown;
    created_at: string;
  }>;
  feedbacks: Array<{
    feedback_id: string;
    session_id: string;
    turn_index: number;
    user_id: string;
    rating: "helpful" | "unhelpful";
    reason_code: string | null;
    note: string | null;
    created_at: string;
    updated_at: string;
  }>;
  kanbanCards: Array<Record<string, unknown>>;
  lastMessageRequest: { content: string; log_paste?: string } | null;
}

function buildSseFrame(event: string, data: unknown): string {
  return `event: ${event}\ndata: ${JSON.stringify(data)}\n\n`;
}

/**
 * Installs deterministic same-origin API mocks for chat E2E flows so mid-stream
 * states (hidden citations while streaming, Hentikan abort) and feedback->Kanban
 * escalation can be asserted without race conditions or mutating live DB state.
 */
type MockMessagePostResult =
  | string
  | {
      status: number;
      contentType?: string;
      body: string;
    };

async function installChatApiMock(
  page: Page,
  options: {
    role: "user_kantor" | "admin_sop";
    onMessagePost?: (body: { content: string; log_paste?: string }) => Promise<MockMessagePostResult>;
  },
): Promise<MockChatState> {
  const now = "2026-12-10T10:00:00Z";
  const state: MockChatState = {
    sessionId: "e2e-chat-session-0001",
    stage: "INTERVIEW",
    verdictKind: null,
    messages: [],
    feedbacks: [],
    kanbanCards: [],
    lastMessageRequest: null,
  };

  await page.route("**/api/v1/**", async (route) => {
    const req = route.request();
    const url = new URL(req.url());
    const path = url.pathname;
    const method = req.method();

    if (path === "/api/v1/auth/login" && method === "POST") {
      await route.fulfill({
        status: 200,
        contentType: "application/json",
        body: JSON.stringify({
          access_token: "e2e-mock-access-token",
          expires_in: 3600,
          refresh_token: "e2e-mock-refresh-token",
          user: {
            user_id: "u-e2e-01",
            username: options.role === "admin_sop" ? "e2e_admin" : "e2e_user",
            role: options.role,
          },
        }),
      });
      return;
    }

    if (path === "/api/v1/auth/me" && method === "GET") {
      await route.fulfill({
        status: 200,
        contentType: "application/json",
        body: JSON.stringify({
          user_id: "u-e2e-01",
          username: options.role === "admin_sop" ? "e2e_admin" : "e2e_user",
          role: options.role,
          expires_at: "2026-12-10T11:00:00Z",
        }),
      });
      return;
    }

    if (path === "/api/v1/auth/logout" && method === "POST") {
      await route.fulfill({ status: 204, body: "" });
      return;
    }

    if (path === "/api/v1/sessions" && method === "GET") {
      await route.fulfill({
        status: 200,
        contentType: "application/json",
        body: JSON.stringify({
          items: [
            {
              session_id: state.sessionId,
              stage: state.stage,
              segment: "EBIS",
              turn_count: state.messages.length,
              created_at: now,
              updated_at: now,
              closed_at: null,
            },
          ],
          next_cursor: null,
        }),
      });
      return;
    }

    if (path === "/api/v1/sessions" && method === "POST") {
      await route.fulfill({
        status: 201,
        contentType: "application/json",
        body: JSON.stringify({
          session_id: state.sessionId,
          stage: "INTERVIEW",
          slots: { segment: "EBIS", environment: null, error_code: null },
          created_at: now,
        }),
      });
      return;
    }

    if (path === `/api/v1/sessions/${state.sessionId}` && method === "GET") {
      await route.fulfill({
        status: 200,
        contentType: "application/json",
        body: JSON.stringify({
          session_id: state.sessionId,
          segment: "EBIS",
          stage: state.stage,
          verdict_kind: state.verdictKind,
          slots: { segment: "EBIS", environment: "Prod", error_code: null },
          fast_path: false,
          closed_at: null,
          messages: state.messages,
        }),
      });
      return;
    }

    if (path === `/api/v1/sessions/${state.sessionId}/feedback` && method === "GET") {
      await route.fulfill({
        status: 200,
        contentType: "application/json",
        body: JSON.stringify({ items: state.feedbacks }),
      });
      return;
    }

    if (path === `/api/v1/sessions/${state.sessionId}/feedback` && method === "POST") {
      const payload = (req.postDataJSON() ?? {}) as {
        turn_index: number;
        rating: "helpful" | "unhelpful";
        reason_code?: string;
        note?: string;
      };
      const fb = {
        feedback_id: `fb-e2e-${String(state.feedbacks.length + 1)}`,
        session_id: state.sessionId,
        turn_index: payload.turn_index,
        user_id: "u-e2e-01",
        rating: payload.rating,
        reason_code: payload.reason_code ?? null,
        note: payload.note ?? null,
        created_at: now,
        updated_at: now,
      };
      state.feedbacks.push(fb);
      if (payload.rating === "unhelpful") {
        state.kanbanCards.unshift({
          card_id: `card-fb-${String(state.kanbanCards.length + 1)}`,
          title: `Feedback Perlu Perbaikan (${payload.reason_code ?? "other"})`,
          description: payload.note ?? "Eskalasi feedback triage dari chat.",
          column_status: "backlog",
          position: 0,
          priority: "high",
          card_kind: "sop_gap",
          workflow_id: null,
          workflow_run_id: null,
          workflow_node_id: null,
          linked_gap_id: null,
          linked_job_id: null,
          assignee_user_id: null,
          created_by: "u-e2e-01",
          review_note: null,
          labels: [],
          due_at: null,
          chat_session_id: null,
          archived_at: null,
          created_at: now,
          updated_at: now,
        });
      }
      await route.fulfill({
        status: 200,
        contentType: "application/json",
        body: JSON.stringify(fb),
      });
      return;
    }

    if (path === `/api/v1/sessions/${state.sessionId}/messages` && method === "POST") {
      const payload = (req.postDataJSON() ?? {}) as { content: string; log_paste?: string };
      state.lastMessageRequest = payload;
      const result: MockMessagePostResult = options.onMessagePost
        ? await options.onMessagePost(payload)
        : buildSseFrame("stage", { stage: "CONFIRM" }) +
          buildSseFrame("token", { delta: "Langkah triage sesuai SOP." }) +
          buildSseFrame("done", { stage: "CONFIRM", verdict_kind: "grounded" });
      if (typeof result === "string") {
        await route.fulfill({
          status: 200,
          contentType: "text/event-stream",
          body: result,
        });
      } else {
        await route.fulfill({
          status: result.status,
          contentType: result.contentType ?? "application/json",
          body: result.body,
        });
      }
      return;
    }

    if (path === "/api/v1/admin/kanban/cards" && method === "GET") {
      await route.fulfill({
        status: 200,
        contentType: "application/json",
        body: JSON.stringify({ items: state.kanbanCards, next_cursor: null }),
      });
      return;
    }

    if (path === "/api/v1/admin/kanban/events" && method === "GET") {
      await route.fulfill({
        status: 200,
        contentType: "text/event-stream",
        body: "",
      });
      return;
    }

    await route.continue();
  });

  return state;
}

async function loginMocked(page: Page, username: string) {
  await page.goto("/app/login");
  await expect(page.getByRole("heading", { name: "Login Kantor" })).toBeVisible();
  await page.getByLabel("Username").fill(username);
  await page.getByLabel("Password").fill("E2eMockPass!2026");
  await page.getByRole("button", { name: "Masuk" }).click();
  await expect(page).toHaveURL(/\/app\/triage/);
}

async function openMockedSession(page: Page, sessionId: string) {
  const sessionButton = page.getByRole("button", {
    name: `Sesi ${sessionId.slice(0, 8)}`,
    exact: true,
  });
  await expect(sessionButton).toBeVisible();
  await sessionButton.click();
  await expect(page).toHaveURL(new RegExp(`/app/triage/${sessionId}$`));
}

test.describe("Chat Core Flows E2E (GapBanner, Citations, Abort, PasteLog, Feedback -> Kanban)", () => {
  test("NO_SOP_MATCH renders GapBanner and grouped SOP citations stay hidden while streaming then render on done", async ({
    page,
  }) => {
    const guard = await attachSecurityGuard(page);

    let releaseGrounded!: () => void;
    const groundedGate = new Promise<void>((resolve) => {
      releaseGrounded = resolve;
    });

    let callIndex = 0;
    const state = await installChatApiMock(page, {
      role: "user_kantor",
      onMessagePost: async () => {
        callIndex += 1;
        if (callIndex === 1) {
          await groundedGate;
          const hits = [
            {
              doc_id: "doc-ebis-order-ao",
              source_filename: "SOP-EBIS-Order-AO.pdf",
              segment: "EBIS",
              doc_version: 2,
              section_heading: "Slide 12 - Buat Quote",
              content_sha256: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
              asset_ids: [],
            },
            {
              doc_id: "doc-ebis-order-ao",
              source_filename: "SOP-EBIS-Order-AO.pdf",
              segment: "EBIS",
              doc_version: 2,
              section_heading: "Slide 13 - Submit Order AO",
              content_sha256: "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
              asset_ids: [],
            },
            {
              doc_id: "doc-ebis-ohs",
              source_filename: "SOP-EBIS-OHS-Check.md",
              segment: "EBIS",
              doc_version: 1,
              section_heading: "Verifikasi Status",
              content_sha256: "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc",
              asset_ids: [],
            },
          ];
          state.stage = "CONFIRM";
          state.verdictKind = "grounded";
          state.messages = [
            {
              turn_index: 1,
              role: "user",
              content: "Bagaimana cara membuat Order AO di Prod EBIS?",
              citations: null,
              created_at: "2026-12-10T10:01:00Z",
            },
            {
              turn_index: 1,
              role: "assistant",
              content: "Buat Quote terlebih dahulu lalu lanjutkan Submit Order AO sesuai SOP EBIS.",
              citations: { status: "grounded", hits, gap: null },
              created_at: "2026-12-10T10:01:02Z",
            },
          ];
          return (
            buildSseFrame("stage", { stage: "CONFIRM" }) +
            buildSseFrame("citations", { status: "grounded", hits, gap: null }) +
            buildSseFrame("token", {
              delta: "Buat Quote terlebih dahulu lalu lanjutkan Submit Order AO sesuai SOP EBIS.",
            }) +
            buildSseFrame("done", { stage: "CONFIRM", verdict_kind: "grounded" })
          );
        }

        // Turn 2: OOS NO_SOP_MATCH -> GapBanner
        const gap = { gap_id: "gap-e2e-oos-01", segment: "EBIS", occurrence_count: 1 };
        state.stage = "VERDICT";
        state.verdictKind = "no_sop_match";
        state.messages.push(
          {
            turn_index: 2,
            role: "user",
            content: "Bagaimana prosedur pengajuan cuti tahunan HR?",
            citations: null,
            created_at: "2026-12-10T10:02:00Z",
          },
          {
            turn_index: 2,
            role: "assistant",
            content: "Tidak ditemukan SOP MO NCX yang cocok untuk topik tersebut.",
            citations: { status: "no_sop_match", hits: [], gap },
            created_at: "2026-12-10T10:02:01Z",
          },
        );
        return (
          buildSseFrame("stage", { stage: "VERDICT" }) +
          buildSseFrame("citations", { status: "no_sop_match", hits: [], gap }) +
          buildSseFrame("token", {
            delta: "Tidak ditemukan SOP MO NCX yang cocok untuk topik tersebut.",
          }) +
          buildSseFrame("done", { stage: "VERDICT", verdict_kind: "no_sop_match" })
        );
      },
    });

    await loginMocked(page, "e2e_user");
    await openMockedSession(page, state.sessionId);

    const composer = page.getByLabel("Pesan triage");
    await expect(composer).toBeVisible();

    // Turn 1: Send grounded query and verify citations stay hidden while streaming.
    await composer.fill("Bagaimana cara membuat Order AO di Prod EBIS?");
    await page.getByRole("button", { name: "Kirim" }).click();

    await expect(page.getByRole("button", { name: "Hentikan" })).toBeVisible();
    await expect(page.getByRole("list", { name: "Sitasi SOP" })).toHaveCount(0);

    // Release SSE response and verify citations appear after streaming completes.
    releaseGrounded();
    await expect(composer).toBeEnabled();
    await expect(page.getByRole("log")).toContainText("Buat Quote terlebih dahulu");

    // Support both native <details> collapsible grouped citations and direct list rendering.
    const summary = page.locator("details summary", { hasText: /Sumber SOP/i }).first();
    if ((await summary.count()) > 0) {
      await expect(summary).toContainText(/2 dokumen · 3 referensi/i);
      const detailsEl = summary.locator("..");
      if ((await detailsEl.getAttribute("open")) === null) {
        await summary.click();
      }
    }
    const citationList = page.getByRole("list", { name: "Sitasi SOP" }).first();
    await expect(citationList).toBeVisible();
    await expect(citationList).toContainText("SOP-EBIS-Order-AO.pdf");
    await expect(citationList).toContainText("SOP-EBIS-OHS-Check.md");

    // Turn 2: OOS query -> GapBanner renders cleanly.
    await composer.fill("Bagaimana prosedur pengajuan cuti tahunan HR?");
    await page.getByRole("button", { name: "Kirim" }).click();
    await expect(composer).toBeEnabled();

    const gapBanner = page.getByRole("status", { name: "SOP-Gap" });
    await expect(gapBanner).toBeVisible();
    await expect(gapBanner.getByRole("heading", { name: "Tidak ada SOP yang cocok" })).toBeVisible();
    await expect(gapBanner).toContainText("gap-e2e-oos-01");
    await expect(gapBanner).toContainText("Segmen: EBIS");

    guard.assertClean();
  });

  test("PasteLogDrawer open/attach/clear and Hentikan mid-stream abort", async ({ page }) => {
    const guard = await attachSecurityGuard(page);

    let releaseNever!: () => void;
    const holdStream = new Promise<void>((resolve) => {
      releaseNever = resolve;
    });

    const state = await installChatApiMock(page, {
      role: "user_kantor",
      onMessagePost: async () => {
        await holdStream;
        return buildSseFrame("done", { stage: "ANALYZE" });
      },
    });

    await loginMocked(page, "e2e_user");
    await openMockedSession(page, state.sessionId);

    // Open PasteLogDrawer, fill, clear, then re-attach.
    const toggleBtn = page.getByRole("button", { name: "Buka Paste Log" });
    await expect(toggleBtn).toBeVisible();
    await toggleBtn.click();
    await expect(page.getByRole("button", { name: "Tutup Paste Log" })).toBeVisible();

    const pasteArea = page.getByLabel("Paste log");
    await expect(pasteArea).toBeVisible();
    const clearBtn = page.getByRole("button", { name: "Kosongkan" });
    await expect(clearBtn).toBeDisabled();

    await pasteArea.fill("[ERROR] ORA-01403: no data found");
    await expect(clearBtn).toBeEnabled();
    await clearBtn.click();
    await expect(pasteArea).toHaveValue("");
    await expect(clearBtn).toBeDisabled();

    const attachedLog = "[ERROR] SBL-DAT-00225: Validation failed on Prod EBIS";
    await pasteArea.fill(attachedLog);

    const composer = page.getByLabel("Pesan triage");
    await composer.fill("Mohon analisa log error Siebel Prod ini.");
    await page.getByRole("button", { name: "Kirim" }).click();

    // Verify Hentikan appears mid-stream and aborts cleanly.
    const stopBtn = page.getByRole("button", { name: "Hentikan" });
    await expect(stopBtn).toBeVisible();
    await expect
      .poll(() => state.lastMessageRequest?.log_paste)
      .toBe(attachedLog);

    await stopBtn.click();
    releaseNever();

    await expect(stopBtn).toBeHidden();
    await expect(composer).toBeEnabled();
    await expect(page.getByRole("alert")).toHaveCount(0);

    guard.assertClean();
  });

  test("Feedback Perlu perbaikan in chat escalates card visible on /app/admin/board", async ({
    page,
  }) => {
    const guard = await attachSecurityGuard(page);
    const noteText = "Langkah Order AO di Prod perlu ditambah pengecekan Quote.";

    const state = await installChatApiMock(page, {
      role: "admin_sop",
      onMessagePost: async () => {
        state.stage = "CONFIRM";
        state.verdictKind = "grounded";
        state.messages = [
          {
            turn_index: 1,
            role: "user",
            content: "Langkah Order AO di Prod EBIS?",
            citations: null,
            created_at: "2026-12-10T10:05:00Z",
          },
          {
            turn_index: 1,
            role: "assistant",
            content: "Lakukan pengecekan account lalu submit Order AO.",
            citations: { status: "grounded", hits: [], gap: null },
            created_at: "2026-12-10T10:05:01Z",
          },
        ];
        return (
          buildSseFrame("stage", { stage: "CONFIRM", fast_path: false, turn_index: 1 }) +
          buildSseFrame("token", { delta: "Lakukan pengecekan account lalu submit Order AO." }) +
          buildSseFrame("done", { stage: "CONFIRM", verdict_kind: "grounded", partial: false })
        );
      },
    });

    await loginMocked(page, "e2e_admin");
    await openMockedSession(page, state.sessionId);

    const composer = page.getByLabel("Pesan triage");
    await composer.fill("Langkah Order AO di Prod EBIS?");
    await page.getByRole("button", { name: "Kirim" }).click();
    await expect(composer).toBeEnabled();

    // Submit "Perlu perbaikan" feedback with reason & note.
    await page.getByRole("button", { name: "Perlu perbaikan" }).click();
    await page.getByLabel("Alasan (opsional)").selectOption("wrong_sop");
    await page.getByLabel(/Catatan \(opsional/i).fill(noteText);

    const feedbackRespPromise = page.waitForResponse(
      (res) =>
        res.request().method() === "POST" &&
        res.url().includes(`/api/v1/sessions/${state.sessionId}/feedback`),
    );
    await page.getByRole("button", { name: "Kirim masukan" }).click();
    expect((await feedbackRespPromise).status()).toBe(200);
    await expect(page.getByText("Masukan tersimpan.")).toBeVisible();

    // Navigate to Kanban board via in-app SPA nav (preserves D1 memory-only JWT) and verify escalated card.
    await page.getByRole("link", { name: "Automation" }).click();
    await expect(page).toHaveURL(/\/app\/admin\/board$/);
    await expect(page.getByRole("heading", { name: "Papan Kanban" })).toBeVisible();
    const backlogCol = page.locator('[data-column="backlog"]');
    await expect(backlogCol).toBeVisible();
    await expect(backlogCol).toContainText("Feedback Perlu Perbaikan (wrong_sop)");
    await expect(backlogCol).toContainText(noteText);

    guard.assertClean();
  });

  test("Multi-topic single-session switches SOP citations across turns without stale carryover", async ({
    page,
  }) => {
    const guard = await attachSecurityGuard(page);
    let callIndex = 0;

    const state = await installChatApiMock(page, {
      role: "user_kantor",
      onMessagePost: async (payload) => {
        callIndex += 1;
        if (callIndex === 1) {
          const hits = [
            {
              doc_id: "doc-ebis-order-ao",
              source_filename: "SOP-EBIS-Order-AO.pdf",
              segment: "EBIS",
              doc_version: 2,
              section_heading: "Pembuatan Order AO",
              content_sha256: "1111111111111111111111111111111111111111111111111111111111111111",
              asset_ids: [],
            },
          ];
          state.stage = "CONFIRM";
          state.verdictKind = "grounded";
          state.messages.push(
            {
              turn_index: 1,
              role: "user",
              content: payload.content,
              citations: null,
              created_at: "2026-12-10T10:10:00Z",
            },
            {
              turn_index: 1,
              role: "assistant",
              content: "Untuk Order AO Prod EBIS, buat Quote terlebih dahulu lalu submit order.",
              citations: { status: "grounded", hits, gap: null },
              created_at: "2026-12-10T10:10:01Z",
            },
          );
          return (
            buildSseFrame("stage", { stage: "CONFIRM", turn_index: 1 }) +
            buildSseFrame("citations", { status: "grounded", hits, gap: null }) +
            buildSseFrame("token", {
              delta: "Untuk Order AO Prod EBIS, buat Quote terlebih dahulu lalu submit order.",
            }) +
            buildSseFrame("done", { stage: "CONFIRM", verdict_kind: "grounded" })
          );
        }

        const hits = [
          {
            doc_id: "doc-ebis-otc-termin",
            source_filename: "SOP-EBIS-OTC-Termin.pdf",
            segment: "EBIS",
            doc_version: 1,
            section_heading: "Validasi Total OTC vs Termin Value",
            content_sha256: "2222222222222222222222222222222222222222222222222222222222222222",
            asset_ids: [],
          },
        ];
        state.stage = "CONFIRM";
        state.verdictKind = "grounded";
        state.messages.push(
          {
            turn_index: 2,
            role: "user",
            content: payload.content,
            citations: null,
            created_at: "2026-12-10T10:11:00Z",
          },
          {
            turn_index: 2,
            role: "assistant",
            content: "Untuk error Total OTC not same with Termin Value, samakan nilai OTC dan termin.",
            citations: { status: "grounded", hits, gap: null },
            created_at: "2026-12-10T10:11:01Z",
          },
        );
        return (
          buildSseFrame("stage", { stage: "CONFIRM", turn_index: 2 }) +
          buildSseFrame("citations", { status: "grounded", hits, gap: null }) +
          buildSseFrame("token", {
            delta: "Untuk error Total OTC not same with Termin Value, samakan nilai OTC dan termin.",
          }) +
          buildSseFrame("done", { stage: "CONFIRM", verdict_kind: "grounded" })
        );
      },
    });

    await loginMocked(page, "e2e_user");
    await openMockedSession(page, state.sessionId);

    const composer = page.getByLabel("Pesan triage");
    await composer.fill("Bagaimana cara membuat Order AO pada environment Prod EBIS?");
    await page.getByRole("button", { name: "Kirim" }).click();
    await expect(composer).toBeEnabled();
    await expect(page.getByRole("log")).toContainText("Untuk Order AO Prod EBIS");

    // Turn 2 switches to a completely different SOP topic in the same session.
    await composer.fill("Kalau error Total OTC not same with Termin Value bagaimana?");
    await page.getByRole("button", { name: "Kirim" }).click();
    await expect(composer).toBeEnabled();
    await expect(page.getByRole("log")).toContainText("samakan nilai OTC dan termin");

    const summaries = page.locator("details summary", { hasText: /Sumber SOP/i });
    const summaryCount = await summaries.count();
    for (let i = 0; i < summaryCount; i += 1) {
      const detailsEl = summaries.nth(i).locator("..");
      if ((await detailsEl.getAttribute("open")) === null) {
        await summaries.nth(i).click();
      }
    }

    const citationLists = page.getByRole("list", { name: "Sitasi SOP" });
    await expect(citationLists).toHaveCount(2);
    await expect(citationLists.nth(0)).toContainText("SOP-EBIS-Order-AO.pdf");
    await expect(citationLists.nth(1)).toContainText("SOP-EBIS-OTC-Termin.pdf");

    guard.assertClean();
  });

  test("Typo query (qoute/instal) retrieves grounded SOP guidance cleanly", async ({ page }) => {
    const guard = await attachSecurityGuard(page);

    const state = await installChatApiMock(page, {
      role: "user_kantor",
      onMessagePost: async (payload) => {
        const hits = [
          {
            doc_id: "doc-ebis-quote-new-install",
            source_filename: "SOP-EBIS-Quote-New-Install.pdf",
            segment: "EBIS",
            doc_version: 3,
            section_heading: "Buat Quote New Install",
            content_sha256: "3333333333333333333333333333333333333333333333333333333333333333",
            asset_ids: [],
          },
        ];
        state.stage = "CONFIRM";
        state.verdictKind = "grounded";
        state.messages = [
          {
            turn_index: 1,
            role: "user",
            content: payload.content,
            citations: null,
            created_at: "2026-12-10T10:15:00Z",
          },
          {
            turn_index: 1,
            role: "assistant",
            content: "Untuk Quote New Install Prod EBIS, pilih akun pelanggan lalu buat Quote baru.",
            citations: { status: "grounded", hits, gap: null },
            created_at: "2026-12-10T10:15:01Z",
          },
        ];
        return (
          buildSseFrame("stage", { stage: "CONFIRM", turn_index: 1 }) +
          buildSseFrame("citations", { status: "grounded", hits, gap: null }) +
          buildSseFrame("token", {
            delta: "Untuk Quote New Install Prod EBIS, pilih akun pelanggan lalu buat Quote baru.",
          }) +
          buildSseFrame("done", { stage: "CONFIRM", verdict_kind: "grounded" })
        );
      },
    });

    await loginMocked(page, "e2e_user");
    await openMockedSession(page, state.sessionId);

    const typoPrompt = "jika buat qoute new instal di Prod EBIS?";
    const composer = page.getByLabel("Pesan triage");
    await composer.fill(typoPrompt);
    await page.getByRole("button", { name: "Kirim" }).click();
    await expect(composer).toBeEnabled();

    expect(state.lastMessageRequest?.content).toBe(typoPrompt);
    await expect(page.getByRole("log")).toContainText("Quote New Install Prod EBIS");

    const summary = page.locator("details summary", { hasText: /Sumber SOP/i }).first();
    if ((await summary.count()) > 0) {
      const detailsEl = summary.locator("..");
      if ((await detailsEl.getAttribute("open")) === null) {
        await summary.click();
      }
    }
    await expect(page.getByRole("list", { name: "Sitasi SOP" }).first()).toContainText(
      "SOP-EBIS-Quote-New-Install.pdf",
    );

    guard.assertClean();
  });

  test("Negative confirmation with inline error correction keeps CONFIRM stage and updates analysis", async ({
    page,
  }) => {
    const guard = await attachSecurityGuard(page);
    let callIndex = 0;

    const state = await installChatApiMock(page, {
      role: "user_kantor",
      onMessagePost: async (payload) => {
        callIndex += 1;
        if (callIndex === 1) {
          state.stage = "CONFIRM";
          state.verdictKind = "grounded";
          state.messages.push(
            {
              turn_index: 1,
              role: "user",
              content: payload.content,
              citations: null,
              created_at: "2026-12-10T10:20:00Z",
            },
            {
              turn_index: 1,
              role: "assistant",
              content: "Analisa awal: periksa status provisioning order di Siebel. Apakah sudah sesuai?",
              citations: { status: "grounded", hits: [], gap: null },
              created_at: "2026-12-10T10:20:01Z",
            },
          );
          return (
            buildSseFrame("stage", { stage: "CONFIRM", turn_index: 1 }) +
            buildSseFrame("token", {
              delta: "Analisa awal: periksa status provisioning order di Siebel. Apakah sudah sesuai?",
            }) +
            buildSseFrame("done", { stage: "CONFIRM", verdict_kind: "grounded" })
          );
        }

        state.stage = "CONFIRM";
        state.verdictKind = "grounded";
        state.messages.push(
          {
            turn_index: 2,
            role: "user",
            content: payload.content,
            citations: null,
            created_at: "2026-12-10T10:21:00Z",
          },
          {
            turn_index: 2,
            role: "assistant",
            content: "Revisi analisa untuk ORA-01403: periksa referensi data pelanggan yang kosong di Siebel.",
            citations: { status: "grounded", hits: [], gap: null },
            created_at: "2026-12-10T10:21:01Z",
          },
        );
        return (
          buildSseFrame("stage", { stage: "CONFIRM", turn_index: 2 }) +
          buildSseFrame("slots", {
            slots: { segment: "EBIS", environment: "Prod", error_code: "ORA-01403" },
            missing: [],
          }) +
          buildSseFrame("token", {
            delta: "Revisi analisa untuk ORA-01403: periksa referensi data pelanggan yang kosong di Siebel.",
          }) +
          buildSseFrame("done", { stage: "CONFIRM", verdict_kind: "grounded" })
        );
      },
    });

    await loginMocked(page, "e2e_user");
    await openMockedSession(page, state.sessionId);

    const composer = page.getByLabel("Pesan triage");
    await composer.fill("Di Prod EBIS, order stuck di provisioning NCX.");
    await page.getByRole("button", { name: "Kirim" }).click();
    await expect(composer).toBeEnabled();
    await expect(page.getByRole("log")).toContainText("Analisa awal:");

    // Send negative confirmation with inline ORA-01403 correction.
    await composer.fill("Belum sesuai, errornya ORA-01403");
    await page.getByRole("button", { name: "Kirim" }).click();
    await expect(composer).toBeEnabled();

    await expect(page.getByRole("log")).toContainText("Revisi analisa untuk ORA-01403");
    // Stage remains CONFIRM (not VERDICT), so Handover Note button stays disabled.
    await expect(page.getByRole("button", { name: "Buat Handover Note" })).toBeDisabled();

    guard.assertClean();
  });

  test("HTTP 413 and 400 message errors render accessible alert banners", async ({ page }) => {
    const guard = await attachSecurityGuard(page);
    let callIndex = 0;

    const state = await installChatApiMock(page, {
      role: "user_kantor",
      onMessagePost: async () => {
        callIndex += 1;
        if (callIndex === 1) {
          return {
            status: 413,
            contentType: "application/json",
            body: JSON.stringify({
              error: {
                code: "PAYLOAD_TOO_LARGE",
                message: "Ukuran pesan atau paste log melebihi batas maksimum.",
                request_id: "req-e2e-413",
              },
            }),
          };
        }
        return {
          status: 400,
          contentType: "application/json",
          body: JSON.stringify({
            error: {
              code: "INVALID_ARGUMENT",
              message: "Format pesan tidak valid.",
              request_id: "req-e2e-400",
            },
          }),
        };
      },
    });

    await loginMocked(page, "e2e_user");
    await openMockedSession(page, state.sessionId);

    const composer = page.getByLabel("Pesan triage");

    // First send triggers HTTP 413 PAYLOAD_TOO_LARGE
    await composer.fill("Pesan uji batas ukuran payload 413.");
    await page.getByRole("button", { name: "Kirim" }).click();
    await expect(composer).toBeEnabled();

    const alertBanner = page.getByRole("alert").first();
    await expect(alertBanner).toBeVisible();
    await expect(alertBanner).toContainText("Pesan melebihi batas ukuran");
    await expect(alertBanner).toContainText("req-e2e-413");

    // Second send triggers HTTP 400 INVALID_ARGUMENT
    await composer.fill("Pesan uji validasi 400.");
    await page.getByRole("button", { name: "Kirim" }).click();
    await expect(composer).toBeEnabled();

    await expect(alertBanner).toBeVisible();
    await expect(alertBanner).toContainText("INVALID_ARGUMENT");
    await expect(alertBanner).toContainText("req-e2e-400");

    guard.assertClean();
  });

  test("Follow-up suggestions chips, Copy Answer, / composer focus, and Escape closes PasteLogDrawer", async ({
    page,
  }) => {
    const guard = await attachSecurityGuard(page);
    let callIndex = 0;

    const state = await installChatApiMock(page, {
      role: "user_kantor",
      onMessagePost: async (payload) => {
        callIndex += 1;
        if (callIndex === 1) {
          state.stage = "CONFIRM";
          state.verdictKind = "grounded";
          state.messages.push(
            {
              turn_index: 1,
              role: "user",
              content: payload.content,
              citations: null,
              created_at: "2026-12-10T10:30:00Z",
            },
            {
              turn_index: 1,
              role: "assistant",
              content: "Periksa konfigurasi Quote sebelum submit Order AO.",
              citations: { status: "grounded", hits: [], gap: null },
              created_at: "2026-12-10T10:30:01Z",
            },
          );
          return (
            buildSseFrame("stage", { stage: "CONFIRM", turn_index: 1 }) +
            buildSseFrame("token", {
              delta: "Periksa konfigurasi Quote sebelum submit Order AO.",
            }) +
            buildSseFrame("suggestions", {
              items: ["Cek status provisioning order?", "Lihat langkah validasi Quote?"],
            }) +
            buildSseFrame("done", { stage: "CONFIRM", verdict_kind: "grounded", partial: false })
          );
        }

        state.stage = "VERDICT";
        state.verdictKind = "grounded";
        state.messages.push(
          {
            turn_index: 2,
            role: "user",
            content: payload.content,
            citations: null,
            created_at: "2026-12-10T10:31:00Z",
          },
          {
            turn_index: 2,
            role: "assistant",
            content: "Validasi Quote selesai sesuai SOP EBIS.",
            citations: { status: "grounded", hits: [], gap: null },
            created_at: "2026-12-10T10:31:01Z",
          },
        );
        return (
          buildSseFrame("stage", { stage: "VERDICT", turn_index: 2 }) +
          buildSseFrame("token", { delta: "Validasi Quote selesai sesuai SOP EBIS." }) +
          buildSseFrame("done", { stage: "VERDICT", verdict_kind: "grounded", partial: false })
        );
      },
    });

    await loginMocked(page, "e2e_user");
    await openMockedSession(page, state.sessionId);

    const composer = page.getByLabel("Pesan triage");
    // Open PasteLogDrawer and close it via Escape.
    await page.getByRole("button", { name: "Buka Paste Log" }).click();
    await expect(page.getByLabel("Paste log")).toBeVisible();
    await page.keyboard.press("Escape");
    await expect(page.getByLabel("Paste log")).toHaveCount(0);

    // Press / outside inputs to focus composer, then submit via Ctrl+Enter.
    await page.locator("main").click();
    await page.keyboard.press("/");
    await expect(composer).toBeFocused();
    await composer.fill("Cek langkah Order AO EBIS");
    await composer.press("Control+Enter");
    await expect(composer).toBeEnabled();

    await expect(page.getByRole("button", { name: "Salin jawaban" })).toBeVisible();
    const chip = page.getByRole("button", { name: "Lihat langkah validasi Quote?" });
    await expect(chip).toBeVisible();
    await chip.click();
    await expect(composer).toBeEnabled();
    expect(state.lastMessageRequest?.content).toBe("Lihat langkah validasi Quote?");
    await expect(page.getByRole("log")).toContainText("Validasi Quote selesai sesuai SOP EBIS.");

    guard.assertClean();
  });
});
