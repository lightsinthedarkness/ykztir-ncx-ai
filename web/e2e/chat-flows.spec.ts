import { expect, test } from "@playwright/test";
import type { Page } from "@playwright/test";
import { attachSecurityGuard, closeOpenSessions, loginViaUi, USER_CREDS } from "./helpers";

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

  test("f7_triage_7_ux_improvements_and_axe_1280_390", async ({ browser }) => {
    const AxeBuilder = (await import("@axe-core/playwright")).default;

    for (const viewport of [
      { width: 1280, height: 720 },
      { width: 390, height: 844 },
    ]) {
      const context = await browser.newContext({ viewport });
      const page = await context.newPage();
      const guard = await attachSecurityGuard(page);

      // Deterministic manual SSE stream controller for in-flight stepper/timer/preview assertions.
      await page.addInitScript(() => {
        const win = window as unknown as {
          __e2eUseManualStream?: boolean;
          __e2eSseControllers?: Array<ReadableStreamDefaultController<Uint8Array>>;
          __e2ePushSse?: (index: number, chunk: string) => void;
          __e2eCloseSse?: (index: number) => void;
        };
        win.__e2eUseManualStream = false;
        win.__e2eSseControllers = [];
        const encoder = new TextEncoder();
        const origFetch = window.fetch.bind(window);
        win.__e2ePushSse = (index: number, chunk: string) => {
          const ctrl = win.__e2eSseControllers?.[index];
          if (ctrl) {
            ctrl.enqueue(encoder.encode(chunk));
          }
        };
        win.__e2eCloseSse = (index: number) => {
          const ctrl = win.__e2eSseControllers?.[index];
          if (ctrl) {
            ctrl.close();
          }
        };
        window.fetch = async (input: RequestInfo | URL, init?: RequestInit) => {
          const url = typeof input === "string" ? input : input instanceof URL ? input.href : input.url;
          if (
            win.__e2eUseManualStream &&
            (init?.method ?? "GET").toUpperCase() === "POST" &&
            /\/api\/v1\/sessions\/[^/]+\/messages$/.test(url)
          ) {
            const stream = new ReadableStream<Uint8Array>({
              start(controller) {
                win.__e2eSseControllers?.push(controller);
              },
            });
            return new Response(stream, {
              status: 200,
              headers: { "Content-Type": "text/event-stream" },
            });
          }
          return origFetch(input, init);
        };
      });

      const nowMs = Date.now();
      const isoAgo = (minutes: number) => new Date(nowMs - minutes * 60_000).toISOString();
      const sessionId = "e2e-f7-session-0001";
      const seededSessions = [
        {
          session_id: sessionId,
          title: "Order AO Stuck Provisioning",
          symptom_preview: "ORA-01403 di Prod EBIS",
          stage: "INTERVIEW",
          segment: "EBIS",
          turn_count: 0,
          created_at: isoAgo(10),
          updated_at: isoAgo(5),
          closed_at: null,
        },
        {
          session_id: "e2e-f7-session-0002",
          title: null,
          symptom_preview: "Error Total OTC Termin Value",
          stage: "CONFIRM",
          segment: "EBIS",
          turn_count: 2,
          created_at: isoAgo(180),
          updated_at: isoAgo(120),
          closed_at: null,
        },
        {
          session_id: "e2e-f7-session-0003",
          title: "Quote New Install Pending",
          symptom_preview: "Validasi quote belum jalan",
          stage: "ANALYZE",
          segment: "RETAIL",
          turn_count: 1,
          created_at: isoAgo(240),
          updated_at: isoAgo(200),
          closed_at: null,
        },
        {
          session_id: "e2e-f7-session-0004",
          title: "Siebel Submit Timeout",
          symptom_preview: "SBL-DAT-00225 timeout",
          stage: "INTERVIEW",
          segment: "WIBS",
          turn_count: 1,
          created_at: isoAgo(300),
          updated_at: isoAgo(260),
          closed_at: null,
        },
        {
          session_id: "e2e-f7-session-0005",
          title: "Asset Diagram Missing",
          symptom_preview: "Screenshot SOP belum muncul",
          stage: "VERDICT",
          segment: "EBIS",
          turn_count: 4,
          created_at: isoAgo(400),
          updated_at: isoAgo(350),
          closed_at: null,
        },
        {
          session_id: "e2e-f7-session-0006",
          title: null,
          symptom_preview: null,
          stage: "INTERVIEW",
          segment: "GENERAL",
          turn_count: 0,
          created_at: isoAgo(500),
          updated_at: isoAgo(480),
          closed_at: null,
        },
      ];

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
              user: { user_id: "u-e2e-01", username: "e2e_user", role: "user_kantor" },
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
              username: "e2e_user",
              role: "user_kantor",
              expires_at: isoAgo(-60),
            }),
          });
          return;
        }
        if (path === "/api/v1/sessions" && method === "GET") {
          await route.fulfill({
            status: 200,
            contentType: "application/json",
            body: JSON.stringify({ items: seededSessions, next_cursor: null }),
          });
          return;
        }
        if (path === `/api/v1/sessions/${sessionId}` && method === "GET") {
          await route.fulfill({
            status: 200,
            contentType: "application/json",
            body: JSON.stringify({
              session_id: sessionId,
              segment: "EBIS",
              stage: "INTERVIEW",
              verdict_kind: null,
              slots: { segment: "EBIS", environment: "Prod", symptom: null, component: null },
              fast_path: false,
              closed_at: null,
              messages: [],
            }),
          });
          return;
        }
        if (path === `/api/v1/sessions/${sessionId}/feedback` && method === "GET") {
          await route.fulfill({
            status: 200,
            contentType: "application/json",
            body: JSON.stringify({ items: [] }),
          });
          return;
        }
        await route.continue();
      });

      await loginMocked(page, "e2e_user");

      // Flow 1: Sidebar title, symptom-only fallback, ID fallback, relative time, and search.
      await expect(page.getByRole("button", { name: "Order AO Stuck Provisioning" })).toBeVisible();
      await expect(page.getByRole("button", { name: "Error Total OTC Termin Value" })).toBeVisible();
      await expect(page.getByRole("button", { name: "Sesi e2e-f7-s" })).toBeVisible();
      await expect(page.getByText(/5 mnt lalu/)).toBeVisible();
      await expect(page.getByText(/2 jam lalu/)).toBeVisible();

      const searchInput = page.getByLabel("Cari sesi");
      await expect(searchInput).toBeVisible();
      await searchInput.fill("Termin Value");
      await expect(page.getByRole("button", { name: "Error Total OTC Termin Value" })).toBeVisible();
      await expect(page.getByRole("button", { name: "Order AO Stuck Provisioning" })).toHaveCount(0);
      await searchInput.fill("");
      await expect(page.getByRole("button", { name: "Order AO Stuck Provisioning" })).toBeVisible();

      // Open session 1.
      await page.getByRole("button", { name: "Order AO Stuck Provisioning" }).click();
      await expect(page).toHaveURL(new RegExp(`/app/triage/${sessionId}$`));

      // Flow 3: Stage labels (scoped strictly to Progres triage list, no "Vonis") & SlotTracker toggle.
      const stageProgress = page.getByRole("list", { name: "Progres triage" });
      await expect(stageProgress.getByText("Info Kendala", { exact: true })).toBeVisible();
      await expect(stageProgress.getByText("Cari SOP", { exact: true })).toBeVisible();
      await expect(stageProgress.getByText("Konfirmasi", { exact: true })).toBeVisible();
      await expect(stageProgress.getByText("Solusi Final", { exact: true })).toBeVisible();
      await expect(page.getByText(/Vonis/i)).toHaveCount(0);
      await expect(page.getByText("User Kantor")).toBeVisible();
      await expect(page.getByText(/Paste log: tidak/i)).toHaveCount(0);

      const slotToggle = page.getByRole("button", { name: "Rincian slot" });
      await expect(slotToggle).toHaveAttribute("aria-expanded", "false");
      await slotToggle.click();
      await expect(page.getByRole("button", { name: "Ringkas slot" })).toHaveAttribute("aria-expanded", "true");
      await expect(page.locator("#slot-tracker-details")).toContainText("Lampiran log: belum ada");
      await page.getByRole("button", { name: "Ringkas slot" }).click();
      await expect(page.getByRole("button", { name: "Rincian slot" })).toHaveAttribute("aria-expanded", "false");

      // Handover Note disabled state & tooltip before VERDICT.
      const handoverBtn = page.getByRole("button", { name: "Buat Handover Note" });
      await expect(handoverBtn).toBeDisabled();
      await expect(handoverBtn).toHaveAttribute("title", "Tersedia setelah tahap Solusi Final selesai");
      await expect(handoverBtn).not.toHaveAttribute("data-highlight", "true");

      // Flow 6: Composer counter hidden < 70%, shown >= 70%, and Paste Log line badge.
      const composer = page.getByLabel("Pesan triage");
      await composer.fill("a".repeat(1000));
      await expect(page.locator("#composer-counter")).toHaveCount(0);
      await composer.fill("a".repeat(12000));
      await expect(page.locator("#composer-counter")).toBeVisible();
      await expect(page.locator("#composer-counter")).toContainText(/KB · 7\d%/);
      await composer.fill("");

      await page.getByRole("button", { name: "Buka Paste Log" }).click();
      await page.getByLabel("Paste log").fill("baris 1\nbaris 2\nbaris 3");
      await expect(page.getByText("Log terlampir · 3 baris")).toBeVisible();
      await page.getByRole("button", { name: "Kosongkan" }).click();
      await page.getByRole("button", { name: "Tutup Paste Log" }).click();

      // Enable deterministic manual SSE stream controller.
      await page.evaluate(() => {
        (window as unknown as { __e2eUseManualStream: boolean }).__e2eUseManualStream = true;
      });

      const verifiedHit = [
        {
          doc_id: "doc-ebis-f7-ux-verified",
          source_filename: "SOP-EBIS-F7-Verified.pdf",
          segment: "EBIS",
          doc_version: 3,
          section_heading: "Solusi Final",
          content_sha256: "d".repeat(64),
          asset_ids: [],
        },
      ];

      // Flow 2: In-flight stepper/timer & neutral early citation preview.
      await composer.fill("Cek solusi final F7");
      await page.getByRole("button", { name: "Kirim" }).click();
      await page.waitForFunction(
        () => ((window as unknown as { __e2eSseControllers?: unknown[] }).__e2eSseControllers?.length ?? 0) === 1,
      );

      await page.evaluate(() => {
        const push = (window as unknown as { __e2ePushSse: (i: number, s: string) => void }).__e2ePushSse;
        push(
          0,
          'event: stage\ndata: {"stage":"ANALYZE","turn_index":1}\n\n' +
            'event: status\ndata: {"phase":"retrieving_sop","label":"Mencari referensi SOP","turn_index":1}\n\n',
        );
      });
      const streamingCard = page.locator('[role="status"][data-step="1"]');
      await expect(streamingCard).toBeVisible();
      await expect(streamingCard).toContainText("Pencarian SOP");
      await expect(streamingCard).toContainText(/\d+ dtk/);

      // Early citation preview is neutral (NOT Terverifikasi yet).
      await page.evaluate((hits) => {
        const push = (window as unknown as { __e2ePushSse: (i: number, s: string) => void }).__e2ePushSse;
        push(
          0,
          `event: citations\ndata: ${JSON.stringify({ status: "matched", hits })}\n\n` +
            'event: status\ndata: {"phase":"verifying_grounding","label":"Memverifikasi terhadap SOP","turn_index":1}\n\n',
        );
      }, verifiedHit);
      await expect(page.locator('[role="status"][data-step="3"]')).toBeVisible();
      await expect(page.getByText("Verifikasi SOP")).toBeVisible();
      await expect(page.getByText("Referensi SOP · Memverifikasi...")).toBeVisible();
      await expect(page.getByText("Terverifikasi", { exact: true })).toHaveCount(0);

      // Verify elapsed timer visibly ticks before completing stream.
      await expect(page.locator('[role="status"][data-step="3"]')).toContainText(/[1-9]\d* dtk/);

      await page.evaluate(() => {
        const win = window as unknown as {
          __e2ePushSse: (i: number, s: string) => void;
          __e2eCloseSse: (i: number) => void;
        };
        win.__e2ePushSse(
          0,
          'event: token\ndata: {"delta":"Langkah verifikasi selesai."}\n\n' +
            'event: done\ndata: {"stage":"CONFIRM","verdict_kind":"grounded","partial":false,"grounding_status":"verified"}\n\n',
        );
        win.__e2eCloseSse(0);
      });
      await expect(composer).toBeEnabled();
      await expect(page.getByText("Terverifikasi", { exact: true })).toBeVisible();

      // Flow 5a: Expand Sumber SOP -> Detail Teknis / Audit.
      const verifiedSummary = page.locator("details summary", { hasText: /Sumber SOP/i }).first();
      await verifiedSummary.click();
      const techSummary = page.locator("details summary", { hasText: "Detail Teknis / Audit" }).first();
      await techSummary.click();
      await expect(page.getByText("doc:")).toBeVisible();
      await expect(page.getByText("sha:")).toBeVisible();

      // Flow 4: CONFIRM quick actions -> focus correction & transition to VERDICT highlighting Handover Note.
      await expect(page.getByRole("button", { name: "Ya, sesuai — Buat Solusi Final" })).toBeVisible();
      await page.getByRole("button", { name: "Koreksi Gejala / Tambah Detail" }).click();
      await expect(composer).toBeFocused();

      await page.getByRole("button", { name: "Ya, sesuai — Buat Solusi Final" }).click();
      await page.waitForFunction(
        () => ((window as unknown as { __e2eSseControllers?: unknown[] }).__e2eSseControllers?.length ?? 0) === 2,
      );
      await page.evaluate(() => {
        const win = window as unknown as {
          __e2ePushSse: (i: number, s: string) => void;
          __e2eCloseSse: (i: number) => void;
        };
        // Flow 5b: Neutral citation pill (grounding_status omitted).
        win.__e2ePushSse(
          1,
          'event: stage\ndata: {"stage":"VERDICT","turn_index":2}\n\n' +
            'event: citations\ndata: {"status":"matched","hits":[{"doc_id":"doc-neutral","source_filename":"SOP-Neutral.pdf","segment":"EBIS","doc_version":1,"section_heading":"Langkah Neutral","content_sha256":"' +
            "e".repeat(64) +
            '","asset_ids":[]}]}\n\n' +
            'event: token\ndata: {"delta":"Solusi final siap."}\n\n' +
            'event: done\ndata: {"stage":"VERDICT","verdict_kind":"grounded","partial":false}\n\n',
        );
        win.__e2eCloseSse(1);
      });
      await expect(composer).toBeEnabled();
      await expect(page.getByText("Referensi SOP", { exact: true })).toBeVisible();
      await expect(handoverBtn).toBeEnabled();
      await expect(handoverBtn).toHaveAttribute("data-highlight", "true");
      await expect(handoverBtn).toHaveAttribute("title", "Buat Handover Note dari solusi final");

      // Flow 5c: Unverified citation pill (grounding_status: "unverified").
      await composer.fill("Cek langkah tanpa verifikasi");
      await page.getByRole("button", { name: "Kirim" }).click();
      await page.waitForFunction(
        () => ((window as unknown as { __e2eSseControllers?: unknown[] }).__e2eSseControllers?.length ?? 0) === 3,
      );
      await page.evaluate(() => {
        const win = window as unknown as {
          __e2ePushSse: (i: number, s: string) => void;
          __e2eCloseSse: (i: number) => void;
        };
        win.__e2ePushSse(
          2,
          'event: stage\ndata: {"stage":"VERDICT","turn_index":3}\n\n' +
            'event: citations\ndata: {"status":"matched","hits":[{"doc_id":"doc-unverified","source_filename":"SOP-Unverified.pdf","segment":"EBIS","doc_version":1,"section_heading":"Perlu Tinjauan","content_sha256":"' +
            "f".repeat(64) +
            '","asset_ids":[]}]}\n\n' +
            'event: token\ndata: {"delta":"Harap verifikasi manual."}\n\n' +
            'event: done\ndata: {"stage":"VERDICT","verdict_kind":"grounded","partial":false,"grounding_status":"unverified"}\n\n',
        );
        win.__e2eCloseSse(2);
      });
      await expect(composer).toBeEnabled();
      await expect(page.getByText("Perlu tinjauan manual", { exact: true })).toBeVisible();

      // Flow 7: Populated state axe & zero horizontal overflow at this viewport width.
      expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(
        viewport.width,
      );
      const a11y = await new AxeBuilder({ page })
        .withTags(["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"])
        .analyze();
      expect(a11y.violations.filter((v) => v.impact === "serious" || v.impact === "critical")).toEqual(
        [],
      );

      guard.assertClean();
      await context.close();
    }
  });
});

// BEGIN_SSE_PARSER
const VALID_TRIAGE_STAGES = new Set(["INTERVIEW", "ANALYZE", "CONFIRM", "VERDICT"]);
const VALID_TURN_PHASES = new Set(["retrieving_sop", "drafting_answer", "verifying_grounding"]);
const VALID_CITATION_STATUSES = new Set(["matched", "no_sop_match", "none"]);
const VALID_VERDICT_KINDS = new Set(["grounded", "no_sop_match"]);
const VALID_GROUNDING_STATUSES = new Set(["verified", "unverified", "not_evaluated"]);

export interface ParsedSseEvent {
  event: string;
  rawData: string;
  data: unknown;
  parseError: string | null;
}

export interface ValidatedSseTurn {
  events: ParsedSseEvent[];
  done: Record<string, unknown>;
  tokenText: string;
  hasMatchedCitations: boolean;
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return value !== null && typeof value === "object" && !Array.isArray(value);
}

function isNonEmptyString(value: unknown): value is string {
  return typeof value === "string" && value.trim().length > 0;
}

function isNonNegativeInt(value: unknown): value is number {
  return typeof value === "number" && Number.isInteger(value) && value >= 0;
}

function assertStageEventPayload(data: Record<string, unknown>): void {
  if (!isNonEmptyString(data.stage) || !VALID_TRIAGE_STAGES.has(data.stage)) {
    throw new Error("SSE validation failed: stage.stage must be a valid TriageStage");
  }
  if (!isNonEmptyString(data.previous_stage) || !VALID_TRIAGE_STAGES.has(data.previous_stage)) {
    throw new Error("SSE validation failed: stage.previous_stage must be a valid TriageStage");
  }
  if (typeof data.fast_path !== "boolean") {
    throw new Error("SSE validation failed: stage.fast_path must be a boolean");
  }
  if (!isNonNegativeInt(data.turn_index)) {
    throw new Error("SSE validation failed: stage.turn_index must be a non-negative integer");
  }
}

function assertStatusEventPayload(data: Record<string, unknown>): void {
  if (!isNonEmptyString(data.phase) || !VALID_TURN_PHASES.has(data.phase)) {
    throw new Error("SSE validation failed: status.phase must be a valid TurnPhase");
  }
  if (!isNonEmptyString(data.label)) {
    throw new Error("SSE validation failed: status.label must be a non-empty string");
  }
  if (!isNonNegativeInt(data.turn_index)) {
    throw new Error("SSE validation failed: status.turn_index must be a non-negative integer");
  }
}

function assertCitationsEventPayload(data: Record<string, unknown>): void {
  if (!isNonEmptyString(data.status) || !VALID_CITATION_STATUSES.has(data.status)) {
    throw new Error("SSE validation failed: citations.status must be a valid CitationStatus");
  }
  if (!Array.isArray(data.hits)) {
    throw new Error("SSE validation failed: citations.hits must be an array");
  }
  for (const hit of data.hits) {
    if (!isRecord(hit)) {
      throw new Error("SSE validation failed: citations.hits entries must be objects");
    }
    if (
      !isNonEmptyString(hit.doc_id) ||
      !isNonEmptyString(hit.source_filename) ||
      !isNonEmptyString(hit.segment) ||
      !isNonEmptyString(hit.section_heading) ||
      !isNonEmptyString(hit.content_sha256)
    ) {
      throw new Error("SSE validation failed: citation hit missing required string fields");
    }
    if (!isNonNegativeInt(hit.doc_version) || hit.doc_version < 1) {
      throw new Error("SSE validation failed: citation hit doc_version must be a positive integer");
    }
    if (!Array.isArray(hit.asset_ids) || !hit.asset_ids.every((id) => typeof id === "string")) {
      throw new Error("SSE validation failed: citation hit asset_ids must be a string array");
    }
  }
}

function assertDoneEventPayload(data: Record<string, unknown>): void {
  if (typeof data.partial !== "boolean" || data.partial !== false) {
    if (data.partial === true) {
      throw new Error("SSE validation failed: done event reported partial=true");
    }
    throw new Error("SSE validation failed: done.partial must be explicitly false");
  }
  if (!isNonEmptyString(data.request_id)) {
    throw new Error("SSE validation failed: done.request_id must be a non-empty string");
  }
  if (data.trace_id !== null && !isNonEmptyString(data.trace_id)) {
    throw new Error("SSE validation failed: done.trace_id must be null or a non-empty string");
  }
  if (!isNonEmptyString(data.stage) || !VALID_TRIAGE_STAGES.has(data.stage)) {
    throw new Error("SSE validation failed: done.stage must be a valid TriageStage");
  }
  if (
    data.verdict_kind !== null &&
    (!isNonEmptyString(data.verdict_kind) || !VALID_VERDICT_KINDS.has(data.verdict_kind))
  ) {
    throw new Error("SSE validation failed: done.verdict_kind must be null or a valid VerdictKind");
  }
  if (data.audit_seq !== null && !isNonNegativeInt(data.audit_seq)) {
    throw new Error("SSE validation failed: done.audit_seq must be null or a non-negative integer");
  }
  if (
    "grounding_status" in data &&
    data.grounding_status !== undefined &&
    (!isNonEmptyString(data.grounding_status) ||
      !VALID_GROUNDING_STATUSES.has(data.grounding_status))
  ) {
    throw new Error(
      "SSE validation failed: done.grounding_status must be a valid GroundingStatus when present",
    );
  }
}

/**
 * Parses an SSE response body into structured `event` + JSON `data` frames.
 * Comment/keepalive blocks (lines starting with `:`) are skipped.
 */
export function parseSseEvents(raw: string): ParsedSseEvent[] {
  const events: ParsedSseEvent[] = [];
  const blocks = String(raw ?? "").split(/\r?\n\r?\n/);
  for (const block of blocks) {
    if (block.trim().length === 0) {
      continue;
    }
    let eventName = "";
    const dataLines: string[] = [];
    let hasEventField = false;
    for (const line of block.split(/\r?\n/)) {
      if (line.length === 0 || line.startsWith(":")) {
        continue;
      }
      const colonIdx = line.indexOf(":");
      const field = colonIdx === -1 ? line : line.slice(0, colonIdx);
      let value = colonIdx === -1 ? "" : line.slice(colonIdx + 1);
      if (value.startsWith(" ")) {
        value = value.slice(1);
      }
      if (field === "event") {
        eventName = value.trim();
        hasEventField = true;
      } else if (field === "data") {
        dataLines.push(value);
      }
    }
    if (!hasEventField && dataLines.length === 0) {
      continue;
    }
    const rawData = dataLines.join("\n");
    let data: unknown = null;
    let parseError: string | null = null;
    if (rawData.length === 0) {
      parseError = "empty SSE data payload";
    } else {
      try {
        data = JSON.parse(rawData);
      } catch (err) {
        parseError = err instanceof Error ? err.message : String(err);
      }
    }
    events.push({
      event: eventName.length > 0 ? eventName : "message",
      rawData,
      data,
      parseError,
    });
  }
  return events;
}

/**
 * Strict fail-closed SSE turn validator (F76-03).
 * Matches `web/src/lib/api/types.ts:364-405`: rejects any `event: error` frame,
 * missing/malformed/non-terminal `event: done`, missing/non-false `done.partial`,
 * invalid `stage`/`status`/`citations`/`done` fields, missing non-empty `token.delta`,
 * or missing progress/citation frame.
 */
export function validateCompletedSseTurn(raw: string): ValidatedSseTurn {
  const events = parseSseEvents(raw);
  if (events.length === 0) {
    throw new Error("SSE validation failed: response contained no SSE frames");
  }

  const errorEvents = events.filter((ev) => ev.event === "error");
  if (errorEvents.length > 0) {
    const first = errorEvents[0];
    const code = isRecord(first?.data) && typeof first.data.code === "string" ? first.data.code : "unknown";
    throw new Error(`SSE validation failed: stream emitted error event (code=${code})`);
  }

  const doneIndices = events
    .map((ev, idx) => (ev.event === "done" ? idx : -1))
    .filter((idx) => idx !== -1);
  if (doneIndices.length !== 1) {
    throw new Error(`SSE validation failed: expected exactly 1 done event, got ${doneIndices.length}`);
  }
  const doneIndex = doneIndices[0];
  if (doneIndex !== events.length - 1) {
    throw new Error("SSE validation failed: done event must be the final frame");
  }
  const doneEvent = events[doneIndex];
  if (!doneEvent || doneEvent.parseError !== null || !isRecord(doneEvent.data)) {
    throw new Error(
      `SSE validation failed: done event payload is not valid JSON object (${doneEvent?.parseError ?? "non-object"})`,
    );
  }
  assertDoneEventPayload(doneEvent.data);

  const phaseFrames = events.filter(
    (ev) => ev.event === "stage" || ev.event === "status" || ev.event === "citations",
  );
  if (phaseFrames.length === 0) {
    throw new Error("SSE validation failed: missing stage/status/citations frame");
  }
  for (const frame of phaseFrames) {
    if (frame.parseError !== null || !isRecord(frame.data)) {
      throw new Error(
        `SSE validation failed: ${frame.event} frame payload is not a valid JSON object`,
      );
    }
    if (frame.event === "stage") {
      assertStageEventPayload(frame.data);
    } else if (frame.event === "status") {
      assertStatusEventPayload(frame.data);
    } else if (frame.event === "citations") {
      assertCitationsEventPayload(frame.data);
    }
  }

  const tokenEvents = events.filter((ev) => ev.event === "token");
  const tokenChunks: string[] = [];
  for (const tokenEvent of tokenEvents) {
    if (tokenEvent.parseError !== null || !isRecord(tokenEvent.data)) {
      throw new Error("SSE validation failed: token frame payload is not a valid JSON object");
    }
    if (typeof tokenEvent.data.delta !== "string") {
      throw new Error("SSE validation failed: token.delta must be a string");
    }
    tokenChunks.push(tokenEvent.data.delta);
  }
  const tokenText = tokenChunks.join("");
  if (tokenText.trim().length === 0) {
    throw new Error("SSE validation failed: stream produced no non-empty token.delta text");
  }

  const hasMatchedCitations = events.some(
    (ev) => ev.event === "citations" && isRecord(ev.data) && ev.data.status === "matched",
  );

  return {
    events,
    done: doneEvent.data,
    tokenText,
    hasMatchedCitations,
  };
}
// END_SSE_PARSER

const hasSeededCandidateEnv = Boolean(
  process.env.E2E_BASE_URL && process.env.E2E_USER_USERNAME && process.env.E2E_USER_PASSWORD,
);

// Smoke mode only: full live seeded browser interactions (search, timer/preview, confirmation,
// handover, and citation details at 1280/390) remain pending live disposable stores.
// Mocked tests above do NOT satisfy live seeded coverage.
if (hasSeededCandidateEnv) {
  test("f7_seeded_candidate_chat_smoke_1280_390", async ({ browser }) => {
    const AxeBuilder = (await import("@axe-core/playwright")).default;

    for (const viewport of [
      { width: 1280, height: 720 },
      { width: 390, height: 844 },
    ]) {
      const context = await browser.newContext({ viewport });
      const page = await context.newPage();
      const guard = await attachSecurityGuard(page);

      // Real login and real session creation against seeded isolated candidate (zero API interception).
      await loginViaUi(page, USER_CREDS);
      const createSessionPromise = page.waitForResponse(
        (res) => res.request().method() === "POST" && /\/api\/v1\/sessions$/.test(res.url()),
      );
      await page
        .getByRole("group", { name: "Pilih segmen SOP" })
        .getByRole("button", { name: "EBIS", exact: true })
        .click();
      await page.getByRole("button", { name: "Mulai sesi", exact: true }).click();
      const createSessionResp = await createSessionPromise;
      expect(createSessionResp.status()).toBe(201);
      await expect(page).toHaveURL(/\/app\/triage\/[^/]+$/);

      await expect(page.getByLabel("Cari sesi")).toBeVisible();

      // StageProgressBar labels scoped strictly to Progres triage list (no "Vonis").
      const stageProgress = page.getByRole("list", { name: "Progres triage" });
      await expect(stageProgress.getByText("Info Kendala", { exact: true })).toBeVisible();
      await expect(stageProgress.getByText("Cari SOP", { exact: true })).toBeVisible();
      await expect(stageProgress.getByText("Konfirmasi", { exact: true })).toBeVisible();
      await expect(stageProgress.getByText("Solusi Final", { exact: true })).toBeVisible();
      await expect(page.getByText(/Vonis/i)).toHaveCount(0);

      // Real SlotTracker toggle.
      const slotToggle = page.getByRole("button", { name: "Rincian slot" });
      await expect(slotToggle).toHaveAttribute("aria-expanded", "false");
      await slotToggle.click();
      await expect(page.getByRole("button", { name: "Ringkas slot" })).toHaveAttribute(
        "aria-expanded",
        "true",
      );
      await expect(page.locator("#slot-tracker-details")).toContainText("Lampiran log: belum ada");
      await page.getByRole("button", { name: "Ringkas slot" }).click();
      await expect(page.getByRole("button", { name: "Rincian slot" })).toHaveAttribute(
        "aria-expanded",
        "false",
      );

      // Composer < 70% / >= 70% character counter threshold.
      const composer = page.getByLabel("Pesan triage");
      await expect(composer).toBeVisible();
      await composer.fill("a".repeat(1000));
      await expect(page.locator("#composer-counter")).toHaveCount(0);
      await composer.fill("a".repeat(12000));
      await expect(page.locator("#composer-counter")).toBeVisible();
      await expect(page.locator("#composer-counter")).toContainText(/KB · 7\d%/);
      await composer.fill("");

      // PasteLog trigger badge.
      await page.getByRole("button", { name: "Buka Paste Log" }).click();
      await page.getByLabel("Paste log").fill("baris 1\nbaris 2\nbaris 3");
      await expect(page.getByText("Log terlampir · 3 baris")).toBeVisible();
      await page.getByRole("button", { name: "Kosongkan" }).click();
      await page.getByRole("button", { name: "Tutup Paste Log" }).click();

      // When E2E_SEEDED_PROMPT is provided, submit a real turn and strictly parse SSE terminal frames.
      const seededPrompt = process.env.E2E_SEEDED_PROMPT?.trim() ?? "";
      if (seededPrompt.length > 0) {
        const messageRespPromise = page.waitForResponse(
          (res) =>
            res.request().method() === "POST" &&
            /\/api\/v1\/sessions\/[^/]+\/messages$/.test(res.url()),
        );
        await composer.fill(seededPrompt);
        await page.getByRole("button", { name: "Kirim", exact: true }).click();
        const messageResp = await messageRespPromise;
        expect(messageResp.status()).toBe(200);
        expect(messageResp.headers()["content-type"] ?? "").toContain("text/event-stream");
        await expect(composer).toBeEnabled({ timeout: 30_000 });

        const sseBody = await messageResp.text();
        const validated = validateCompletedSseTurn(sseBody);

        const chatLog = page.getByRole("log");
        await expect(chatLog).toContainText(seededPrompt);
        await expect(chatLog.getByText("Asisten", { exact: true })).toBeVisible();
        if (validated.hasMatchedCitations) {
          await expect(page.getByLabel("Ringkasan verifikasi SOP")).toBeVisible();
        }
      }

      // Zero horizontal overflow + WCAG 2.2 AA axe scan at both widths.
      expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(
        viewport.width,
      );
      const a11y = await new AxeBuilder({ page })
        .withTags(["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"])
        .analyze();
      expect(
        a11y.violations.filter((v) => v.impact === "serious" || v.impact === "critical"),
      ).toEqual([]);

      await closeOpenSessions(page);
      guard.assertClean();
      await context.close();
    }
  });
}
